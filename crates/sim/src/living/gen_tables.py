"""Generate `tables.rs` from the decompiled game source.

Usage:
    python -I gen_tables.py <path/to/src/net/minecraft> [output.rs]

The argument is the `net/minecraft` directory of the decompiled source tree.
The output defaults to `tables.rs` next to this script. If `rustfmt` is on
PATH the output is formatted with it afterwards.

The Java is read with regexes and a small parenthesis-aware splitter; there is
no Java parser. Anything that does not have the shape this script expects
raises an error rather than being guessed.

Number handling:
- Java `float` literals (`0.98F`) are rounded to the nearest f32 exactly
  (via fractions, so there is no double rounding).
- f32 fields are printed with the shortest digits that give back the same f32.
- f64 fields fed from a Java float (e.g. `0.25F`, or an attachment
  `passengerAttachments(0.5125F)`) are the f32 value widened to double, like
  Java does; values written as double literals stay as they are.
- The default eye height is `height * 0.85F` done in f32.
"""

import os
import re
import struct
import subprocess
import sys
from fractions import Fraction

# --------------------------------------------------------------------------
# Numbers


def _f32_bits(x):
    return struct.unpack("<I", struct.pack("<f", x))[0]


def _f32_from_bits(b):
    return struct.unpack("<f", struct.pack("<I", b))[0]


def f32_round(x):
    """Round a double to f32 (one rounding; fine when x is exact)."""
    return struct.unpack("<f", struct.pack("<f", x))[0]


def f32_from_decimal(text):
    """Nearest f32 to the decimal text, ties to even, without double rounding."""
    exact = Fraction(text)
    approx = f32_round(float(text))
    if approx == 0.0 and exact == 0:
        return 0.0
    bits = _f32_bits(approx)
    cands = {approx}
    for d in (-1, 1):
        nb = bits + d
        if 0 <= nb < 0xFFFFFFFF:
            v = _f32_from_bits(nb)
            if v == v and abs(v) != float("inf"):
                cands.add(v)
    best = min(
        cands,
        key=lambda c: (abs(Fraction(c) - exact), _f32_bits(c) & 1),
    )
    return best


def parse_java_number(text):
    """Return (value, is_float) for a Java numeric literal, value as Python float.

    For float literals the value is the exact f32 value (widened to double)."""
    t = text.strip().replace("_", "")
    m = re.fullmatch(r"([-+]?)((?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?)([fFdDlL]?)", t)
    if not m:
        raise ValueError("not a numeric literal: %r" % text)
    sign, body, suffix = m.groups()
    if suffix in ("f", "F"):
        v = f32_from_decimal(body)
        return (-v if sign == "-" else v), True
    v = float(Fraction(body))
    return (-v if sign == "-" else v), False


def rust_f64(v):
    s = repr(float(v))
    if s in ("inf", "-inf", "nan"):
        raise ValueError(v)
    if "e" in s:
        mant, exp = s.split("e")
        if "." not in mant:
            mant += ".0"
        s = mant + "e" + exp
    elif "." not in s:
        s += ".0"
    return s


def rust_f32(v):
    """Shortest decimal that reads back as the same f32."""
    assert f32_round(v) == v, v
    for p in range(1, 10):
        s = "%.*g" % (p, v)
        if f32_from_decimal(s) == v:
            break
    else:
        raise ValueError(v)
    if "e" in s:
        mant, exp = s.split("e")
        if "." not in mant:
            mant += ".0"
        s = mant + "e" + str(int(exp))
    elif "." not in s:
        s += ".0"
    return s


def rust_str(s):
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


# --------------------------------------------------------------------------
# Java text helpers


def strip_comments(src):
    out = []
    i, n = 0, len(src)
    while i < n:
        c = src[i]
        if c == '"':
            j = i + 1
            while src[j] != '"':
                j += 2 if src[j] == "\\" else 1
            out.append(src[i : j + 1])
            i = j + 1
        elif c == "'":
            j = i + 1
            while src[j] != "'":
                j += 2 if src[j] == "\\" else 1
            out.append(src[i : j + 1])
            i = j + 1
        elif src.startswith("//", i):
            j = src.find("\n", i)
            i = n if j < 0 else j
        elif src.startswith("/*", i):
            j = src.find("*/", i + 2)
            i = j + 2
        else:
            out.append(c)
            i += 1
    return "".join(out)


OPEN = "([{"
CLOSE = ")]}"


def match_close(s, i):
    """Index of the bracket closing the one at s[i]."""
    depth = 0
    j = i
    while j < len(s):
        c = s[j]
        if c == '"':
            j += 1
            while s[j] != '"':
                j += 2 if s[j] == "\\" else 1
        elif c in OPEN:
            depth += 1
        elif c in CLOSE:
            depth -= 1
            if depth == 0:
                return j
        j += 1
    raise ValueError("unbalanced brackets")


def split_top(s, sep):
    """Split s on sep at bracket depth 0, outside strings."""
    parts, depth, cur = [], 0, []
    i = 0
    while i < len(s):
        c = s[i]
        if c == '"':
            j = i + 1
            while s[j] != '"':
                j += 2 if s[j] == "\\" else 1
            cur.append(s[i : j + 1])
            i = j + 1
            continue
        if c in OPEN:
            depth += 1
        elif c in CLOSE:
            depth -= 1
        if c == sep and depth == 0:
            parts.append("".join(cur))
            cur = []
        else:
            cur.append(c)
        i += 1
    parts.append("".join(cur))
    return [p.strip() for p in parts]


def split_args(s):
    s = s.strip()
    if not s:
        return []
    return split_top(s, ",")


def chain(expr):
    """Split `a.b(x).<T>c(y).d` into [(name, args-or-None), ...] at depth 0.

    Segment names keep a leading `new ` if present; leading generic
    arguments (`<T>`) are dropped."""
    segs = []
    for seg in split_top(expr.strip(), "."):
        seg = seg.strip()
        seg = re.sub(r"^<[^()]*>\s*", "", seg)
        p = seg.find("(")
        if p < 0:
            segs.append((seg, None))
            continue
        q = match_close(seg, p)
        if seg[q + 1 :].strip():
            raise ValueError("unexpected text after call: %r" % seg)
        segs.append((seg[:p].strip(), split_args(seg[p + 1 : q])))
    return segs


def calls_after(segs, start_name):
    """Calls after the first segment named start_name."""
    for i, (n, _a) in enumerate(segs):
        if n == start_name:
            return segs[i + 1 :]
    raise ValueError("no %s in chain" % start_name)


def java_string(s):
    m = re.fullmatch(r'\s*"((?:[^"\\]|\\.)*)"\s*', s)
    if not m:
        raise ValueError("not a string literal: %r" % s)
    return m.group(1)


def default_namespace(expr):
    m = re.fullmatch(r'\s*Identifier\.withDefaultNamespace\(\s*"([^"]*)"\s*\)\s*', expr)
    if not m:
        raise ValueError("not Identifier.withDefaultNamespace: %r" % expr)
    return "minecraft:" + m.group(1)


def field_initializers(src, type_pattern):
    """Yield (name, initializer text) for `<mods> <type> NAME = <init>;` fields.

    The initializer ends at the first `;` at depth 0."""
    pat = re.compile(r"(?m)^\s*(?:(?:public|private|protected|static|final)\s+)*" + type_pattern + r"\s+([A-Z][A-Z0-9_]*)\s*=\s*")
    for m in pat.finditer(src):
        start = m.end()
        depth = 0
        j = start
        while True:
            c = src[j]
            if c == '"':
                j += 1
                while src[j] != '"':
                    j += 2 if src[j] == "\\" else 1
            elif c in OPEN:
                depth += 1
            elif c in CLOSE:
                depth -= 1
            elif c == ";" and depth == 0:
                break
            j += 1
        yield m.group(1), src[start:j].strip()


# --------------------------------------------------------------------------
# Source tree


class Source:
    def __init__(self, root):
        self.root = root  # .../net/minecraft
        self.by_simple = {}
        for dp, _dn, fns in os.walk(root):
            for fn in fns:
                if fn.endswith(".java"):
                    self.by_simple.setdefault(fn[:-5], []).append(os.path.join(dp, fn))
        self._cache = {}

    def read(self, path):
        if path not in self._cache:
            with open(path, encoding="utf-8") as f:
                self._cache[path] = strip_comments(f.read())
        return self._cache[path]

    def path(self, rel):
        return os.path.join(self.root, *rel.split("/"))

    def text(self, rel):
        return self.read(self.path(rel))

    def resolve_class(self, name, from_path):
        """Path of class `name` as seen from the file at from_path."""
        src = self.read(from_path)
        m = re.search(r"(?m)^import\s+net\.minecraft\.([\w.]+)\." + re.escape(name) + r"\s*;", src)
        if m:
            p = os.path.join(self.root, *m.group(1).split("."), name + ".java")
            if os.path.exists(p):
                return p
        same = os.path.join(os.path.dirname(from_path), name + ".java")
        if os.path.exists(same):
            return same
        cands = self.by_simple.get(name, [])
        if len(cands) == 1:
            return cands[0]
        raise ValueError("cannot resolve class %s from %s" % (name, from_path))

    def superclass(self, path):
        src = self.read(path)
        cls = os.path.basename(path)[:-5]
        m = re.search(r"\bclass\s+" + cls + r"\b(?:<[^{]*?>)?\s+extends\s+([\w.]+)", src)
        if not m:
            return None
        return self.resolve_class(m.group(1).split(".")[-1], path)


# --------------------------------------------------------------------------
# Id tables


def ids_from(src, pattern):
    """Map constant name -> id string, from `NAME = <pattern with one group>`."""
    out = {}
    for m in re.finditer(r"\b([A-Z][A-Z0-9_]*)\s*=\s*" + pattern, src):
        out[m.group(1)] = "minecraft:" + m.group(2 if m.lastindex >= 2 else 1)
    return out


def simple_ids(src, func):
    return {m.group(1): "minecraft:" + m.group(2) for m in re.finditer(r"\b([A-Z][A-Z0-9_]*)\s*=\s*" + func + r'\(\s*"([a-z0-9_./]+)"\s*\)', src)}


# --------------------------------------------------------------------------
# Attributes


def load_attributes(src):
    text = src.text("world/entity/ai/attributes/Attributes.java")
    attrs = []  # (CONST, id, default, min, max)
    for name, init in field_initializers(text, r"Holder<Attribute>"):
        segs = chain(init)
        n, args = segs[0]
        if n != "register" or len(args) != 2:
            raise ValueError("Attributes.%s: %s" % (name, init))
        aid = "minecraft:" + java_string(args[0])
        inner = chain(args[1])
        if inner[0][0] != "new RangedAttribute":
            raise ValueError("Attributes.%s is not a RangedAttribute" % name)
        a = inner[0][1]
        vals = [parse_java_number(x)[0] for x in a[1:4]]
        attrs.append((name, aid, vals[0], vals[1], vals[2]))
    return attrs


# --------------------------------------------------------------------------
# Entity types


def load_entity_types(src):
    ids = simple_ids(src.text("world/entity/EntityTypeIds.java"), "create")
    path = src.path("world/entity/EntityTypes.java")
    text = src.read(path)
    consts = {}
    for m in re.finditer(r"static final (?:float|double) ([A-Z_]+) = ([-0-9.eEfFdD]+);", text):
        consts[m.group(1)] = m.group(2)

    def num(expr):
        expr = expr.strip()
        if expr in consts:
            expr = consts[expr]
        return parse_java_number(expr)

    def vec3(expr):
        expr = expr.strip()
        m = re.fullmatch(r"([A-Z]\w*)\.([A-Z_]+)", expr)
        if m:
            cpath = src.resolve_class(m.group(1), path)
            ctext = src.read(cpath)
            mm = re.search(r"static final Vec3 " + m.group(2) + r"\s*=\s*(new Vec3\([^;]*\));", ctext)
            if not mm:
                raise ValueError("cannot resolve Vec3 constant " + expr)
            expr = mm.group(1)
        segs = chain(expr)
        if len(segs) != 1 or segs[0][0] != "new Vec3":
            raise ValueError("not a Vec3: " + expr)
        return [num(a)[0] for a in segs[0][1]]

    types = []
    for name, init in field_initializers(text, r"EntityType<[^=]*?>"):
        segs = chain(init)
        if segs[0][0] != "register":
            raise ValueError("EntityTypes.%s: %s" % (name, init))
        key_expr, builder = segs[0][1]
        km = re.fullmatch(r"EntityTypeIds\.([A-Z0-9_]+)", key_expr)
        tid = ids[km.group(1)]
        bsegs = chain(builder)
        names = [s[0] for s in bsegs]
        start = "of" if "of" in names else "createNothing"
        width = height = None
        width_f = height_f = None
        eye = None
        fire_immune = no_loot = False
        passengers, vehicles = [], []
        for meth, args in calls_after(bsegs, start):
            if meth == "sized":
                (width, _), (height, _) = num(args[0]), num(args[1])
                eye = None  # sized() makes fresh dimensions, dropping an earlier eyeHeight
            elif meth == "eyeHeight":
                eye = num(args[0])[0]
            elif meth == "fireImmune":
                fire_immune = True
            elif meth == "noLootTable":
                no_loot = True
            elif meth == "passengerAttachments":
                for a in args:
                    if a.startswith("new ") or re.fullmatch(r"[A-Z]\w*\.[A-Z_]+", a):
                        passengers.append(vec3(a))
                    else:
                        passengers.append([0.0, num(a)[0], 0.0])
            elif meth == "vehicleAttachment":
                vehicles.append(vec3(args[0]))
            elif meth == "ridingOffset":
                v, _ = num(args[0])
                vehicles.append([0.0, -v, 0.0])
            elif meth == "attach":
                kind = args[0].strip()
                if kind == "EntityAttachment.PASSENGER":
                    pt = vec3(args[1]) if len(args) == 2 else [num(a)[0] for a in args[1:]]
                    passengers.append(pt)
                elif kind == "EntityAttachment.VEHICLE":
                    pt = vec3(args[1]) if len(args) == 2 else [num(a)[0] for a in args[1:]]
                    vehicles.append(pt)
                elif kind in ("EntityAttachment.NAME_TAG", "EntityAttachment.WARDEN_CHEST"):
                    pass
                else:
                    raise ValueError("unknown attachment %s in %s" % (kind, name))
            elif meth in (
                "clientTrackingRange", "updateInterval", "noUpdateInterval", "noSave", "noSummon",
                "immuneTo", "canSpawnFarFromPlayer", "requiredFeatures", "notInPeaceful",
                "dontTrackDeltas", "spawnDimensionsScale", "nameTagOffset",
            ):
                pass
            else:
                raise ValueError("unknown builder method %s in EntityTypes.%s" % (meth, name))
        if width is None:
            # Builder default: EntityDimensions.scalable(0.6F, 1.8F)
            width, height = f32_from_decimal("0.6"), f32_from_decimal("1.8")
        if eye is None:
            eye = f32_round(height * f32_from_decimal("0.85"))
        if not passengers:
            passengers = [[0.0, height, 0.0]]
        if not vehicles:
            vehicles = [[0.0, 0.0, 0.0]]
        types.append(dict(
            const=name, id=tid, width=width, height=height, eye=eye, fixed=False,
            fire_immune=fire_immune, no_loot=no_loot, passengers=passengers, vehicle=vehicles,
            attributes=[],
        ))
    # Every builder in EntityTypes uses sized() (EntityDimensions.scalable); check
    # that EntityType.Builder has no way to make fixed dimensions.
    btext = src.text("world/entity/EntityType.java")
    bpart = btext[btext.index("public static class Builder"):]
    if "EntityDimensions.fixed" in bpart:
        raise ValueError("EntityType.Builder can now make fixed dimensions; update the script")
    return types


# --------------------------------------------------------------------------
# Default attributes


class AttributeResolver:
    def __init__(self, src, attr_by_const):
        self.src = src
        self.attr = attr_by_const  # CONST -> (id, default)

    def find_method(self, cls_path, method):
        """(path, body) of a static method, searching superclasses."""
        p = cls_path
        while p:
            text = self.src.read(p)
            m = re.search(r"static\s+AttributeSupplier\.Builder\s+" + method + r"\s*\(\s*\)\s*\{", text)
            if m:
                b = text.index("{", m.start())
                e = match_close(text, b)
                return p, text[b + 1 : e]
            p = self.src.superclass(p)
        raise ValueError("no method %s in %s or its superclasses" % (method, cls_path))

    def eval_expr(self, expr, ctx_path):
        """Evaluate a builder expression into an ordered list of [attr_const, value]."""
        segs = chain(expr)
        # head: [Qualifier.]method()
        i = 0
        quals = []
        while segs[i][1] is None:
            quals.append(segs[i][0])
            i += 1
        head, hargs = segs[i]
        if hargs:
            raise ValueError("head call with arguments: " + expr)
        if quals == ["AttributeSupplier"] and head == "builder":
            entries = []
        else:
            if quals:
                cpath = self.src.resolve_class(quals[-1], ctx_path)
            else:
                cpath = ctx_path
            mpath, body = self.find_method(cpath, head)
            stmts = [s for s in split_top(body, ";") if s]
            if len(stmts) != 1 or not stmts[0].startswith("return "):
                raise ValueError("unexpected body for %s: %r" % (head, body))
            entries = self.eval_expr(stmts[0][len("return ") :], mpath)
        for meth, args in segs[i + 1 :]:
            if meth == "build":
                continue
            if meth != "add":
                raise ValueError("unexpected call %s in %s" % (meth, expr))
            am = re.fullmatch(r"Attributes\.([A-Z_]+)", args[0])
            const = am.group(1)
            if len(args) == 1:
                value = self.attr[const][1]
            else:
                value = parse_java_number(args[1])[0]
            for e in entries:
                if e[0] == const:
                    e[1] = value
                    break
            else:
                entries.append([const, value])
        return entries


def load_default_attributes(src, types, attrs):
    path = src.path("world/entity/ai/attributes/DefaultAttributes.java")
    text = src.read(path)
    m = re.search(r"SUPPLIERS\s*=\s*", text)
    end = text.index(".build();", m.end()) + len(".build()")
    segs = chain(text[m.end() : end])
    res = AttributeResolver(src, {c: (i, d) for c, i, d, _a, _b in attrs})
    by_const = {t["const"]: t for t in types}
    count = 0
    for meth, args in calls_after(segs, "builder"):
        if meth == "build":
            continue
        if meth != "put":
            raise ValueError("unexpected %s in SUPPLIERS" % meth)
        tm = re.fullmatch(r"EntityTypes\.([A-Z0-9_]+)", args[0])
        t = by_const[tm.group(1)]
        if t["attributes"]:
            raise ValueError("duplicate supplier for " + t["id"])
        entries = res.eval_expr(args[1], path)
        t["attributes"] = [(res.attr[c][0], v) for c, v in entries]
        count += 1
    return count


# --------------------------------------------------------------------------
# Tags


def load_tags(src, provider_rel, tags_rel, tags_cls, elem_ids, elem_cls):
    tag_ids = simple_ids(src.text(tags_rel), "create")
    text = src.text(provider_rel)
    m = re.search(r"void addTags\([^)]*\)\s*\{", text)
    b = text.index("{", m.start())
    body = text[b + 1 : match_close(text, b)]
    raw = {}  # tag id -> list of ("e", id) / ("t", tag id)
    order = []
    for stmt in split_top(body, ";"):
        if not stmt:
            continue
        segs = chain(stmt)
        if segs[0] != ("this", None) or segs[1][0] != "tag":
            raise ValueError("unexpected statement in %s: %r" % (provider_rel, stmt))
        tm = re.fullmatch(tags_cls + r"\.([A-Z0-9_]+)", segs[1][1][0])
        tid = tag_ids[tm.group(1)]
        if tid not in raw:
            raw[tid] = []
            order.append(tid)
        for meth, args in segs[2:]:
            for a in args:
                if meth == "add":
                    em = re.fullmatch(elem_cls + r"\.([A-Z0-9_]+)", a)
                    raw[tid].append(("e", elem_ids[em.group(1)]))
                elif meth == "addTag":
                    em = re.fullmatch(tags_cls + r"\.([A-Z0-9_]+)", a)
                    raw[tid].append(("t", tag_ids[em.group(1)]))
                else:
                    raise ValueError("unexpected %s in %s" % (meth, provider_rel))

    resolved = {}

    def resolve(tid, stack=()):
        if tid in resolved:
            return resolved[tid]
        if tid in stack:
            raise ValueError("tag cycle at " + tid)
        if tid not in raw:
            raise ValueError("tag %s is referenced but not defined in %s" % (tid, provider_rel))
        out = []
        for kind, v in raw[tid]:
            items = [v] if kind == "e" else resolve(v, stack + (tid,))
            for x in items:
                if x not in out:
                    out.append(x)
        resolved[tid] = out
        return out

    return [(t, resolve(t)) for t in order]


# --------------------------------------------------------------------------
# Mob effects


def load_effects(src, attr_ids):
    epath = src.path("world/effect/MobEffects.java")
    text = src.read(epath)
    ids = src.read(src.path("world/effect/MobEffectIds.java"))
    effects = []
    for name, init in field_initializers(text, r"Holder<MobEffect>"):
        segs = chain(init)
        if segs[0][0] != "register":
            raise ValueError("MobEffects.%s: %s" % (name, init))
        key = re.fullmatch(r"MobEffectIds\.([A-Z_]+)", segs[0][1][0])
        km = key and re.search(r"MobEffect> %s = (?:\w+\.)?\w+\((\"\w+\")\)" % key.group(1), ids)
        if not km:
            raise ValueError("MobEffects.%s: %s" % (name, segs[0][1][0]))
        eid = "minecraft:" + java_string(km.group(1))
        inner = chain(segs[0][1][1])
        ctor, cargs = inner[0]
        cm = re.fullmatch(r"new (\w+)", ctor)
        cls = cm.group(1)
        cat = re.fullmatch(r"MobEffectCategory\.([A-Z]+)", cargs[0]).group(1).lower()
        # instantaneous: class is (or extends) InstantaneousMobEffect
        p = src.resolve_class(cls, epath)
        inst = False
        while p:
            if os.path.basename(p) == "InstantaneousMobEffect.java":
                inst = True
                break
            p = src.superclass(p)
        cls_name = cls
        if cls == "HealOrHarmMobEffect":
            flag = cargs[2].strip()
            if flag not in ("true", "false"):
                raise ValueError("HealOrHarmMobEffect flag: " + flag)
            # constructor (category, color, isHarm): check the parameter name
            hpath = src.resolve_class(cls, epath)
            htext = src.read(hpath)
            hm = re.search(r"HealOrHarmMobEffect\(\s*final MobEffectCategory \w+,\s*final int \w+,\s*final boolean (\w+)\s*\)", htext)
            if not hm or hm.group(1) != "isHarm":
                raise ValueError("HealOrHarmMobEffect constructor changed")
            cls_name += ":harm" if flag == "true" else ":heal"
        mods = []
        for meth, args in inner[1:]:
            if meth == "addAttributeModifier":
                am = re.fullmatch(r"Attributes\.([A-Z_]+)", args[0])
                mid = default_namespace(args[1])
                amount = parse_java_number(args[2])[0]
                op = re.fullmatch(r"AttributeModifier\.Operation\.([A-Z_]+)", args[3]).group(1).lower()
                mods.append((attr_ids[am.group(1)], mid, amount, op))
            elif meth in ("setBlendDuration", "withSoundOnAdded"):
                pass
            else:
                raise ValueError("unknown MobEffect call %s in %s" % (meth, name))
        effects.append(dict(id=eid, category=cat, inst=inst, cls=cls_name, mods=mods))
    return effects


# --------------------------------------------------------------------------
# Item gear


def load_gear(src, attr_ids):
    ipath = src.path("world/item/Items.java")
    text = src.read(ipath)
    item_ids = simple_ids(src.text("references/ItemIds.java"), "create")
    bi_text = src.text("references/BlockItemIds.java")
    block_item_ids = {}
    for m in re.finditer(r"\b([A-Z][A-Z0-9_]*)\s*=\s*BlockItemId\.create\(([^;]*)\);", bi_text):
        args = split_args(m.group(2))
        block_item_ids[m.group(1)] = "minecraft:" + java_string(args[-1])
    # Colour collections: `createSimpleColored("x")` -> "<color>_x" in ColorCollection.VALUES order.
    cc_text = src.text("world/level/block/ColorCollection.java")
    vm = re.search(r"VALUES\s*=\s*new ColorCollection<>\(([^;]*)\);", cc_text)
    dye_text = src.text("world/item/DyeColor.java")
    dye_names = {m.group(1): m.group(2) for m in re.finditer(r'(?m)^\s*([A-Z_]+)\(\d+,\s*"([a-z_]+)"', dye_text)}
    colors = [dye_names[re.fullmatch(r"DyeColor\.([A-Z_]+)", a).group(1)] for a in split_args(vm.group(1))]
    colored = {}
    for fname, ftext in (("ItemIds", src.text("references/ItemIds.java")), ("BlockItemIds", bi_text)):
        for m in re.finditer(r'\b([A-Z][A-Z0-9_]*)\s*=\s*createSimpleColored\(\s*"([a-z_]+)"\s*\)', ftext):
            colored[fname + "." + m.group(1)] = ["minecraft:%s_%s" % (c, m.group(2)) for c in colors]

    # Armor types and materials
    at_text = src.text("world/item/equipment/ArmorType.java")
    armor_types = {}
    for m in re.finditer(r'(?m)^\s*([A-Z]+)\(EquipmentSlot\.([A-Z]+),\s*\d+,\s*"([a-z]+)"\)', at_text):
        armor_types[m.group(1)] = (m.group(2), m.group(3))
    am_text = src.text("world/item/equipment/ArmorMaterials.java")
    mk = re.search(r"makeDefense\(([^)]*)\)\s*\{(.*?)\n   \}", am_text, re.S)
    params = [p.split()[-1] for p in split_args(mk.group(1))]
    mapof = re.search(r"Map\.of\(([^;]*?)\)\s*\)\s*;", mk.group(2), re.S)
    margs = split_args(mapof.group(1))
    param_type = {}
    for k, v in zip(margs[0::2], margs[1::2]):
        param_type[v.strip()] = re.fullmatch(r"ArmorType\.([A-Z]+)", k).group(1)
    materials = {}
    for name, init in field_initializers(am_text, r"ArmorMaterial"):
        segs = chain(init)
        if segs[0][0] != "new ArmorMaterial":
            raise ValueError("ArmorMaterials." + name)
        a = segs[0][1]
        dsegs = chain(a[1])
        if dsegs[0][0] != "makeDefense":
            raise ValueError("ArmorMaterials.%s defense" % name)
        defense = {param_type[p]: int(v) for p, v in zip(params, dsegs[0][1])}
        tough, tough_is_f = parse_java_number(a[4])
        kb, kb_is_f = parse_java_number(a[5])
        materials[name] = dict(defense=defense, toughness=tough, kb=kb)
    # Check ArmorMaterial.createAttributes still has the shape copied below.
    amat = src.text("world/item/equipment/ArmorMaterial.java")
    for pat in (
        r'Identifier\.withDefaultNamespace\("armor\." \+ type\.getName\(\)\)',
        r"EquipmentSlotGroup\.bySlot\(type\.getSlot\(\)\)",
        r"modifiers\.add\(Attributes\.ARMOR, new AttributeModifier\(modifierId, defense, AttributeModifier\.Operation\.ADD_VALUE\), slotGroup\);",
        r"modifiers\.add\(Attributes\.ARMOR_TOUGHNESS, new AttributeModifier\(modifierId, this\.toughness, AttributeModifier\.Operation\.ADD_VALUE\), slotGroup\);",
        r"if \(this\.knockbackResistance > 0\.0F\) \{\s*modifiers\.add\(\s*Attributes\.KNOCKBACK_RESISTANCE, new AttributeModifier\(modifierId, this\.knockbackResistance, AttributeModifier\.Operation\.ADD_VALUE\), slotGroup\s*\);\s*\}",
        r"this\.defense\.getOrDefault\(type, 0\)",
    ):
        if not re.search(pat, amat):
            raise ValueError("ArmorMaterial.createAttributes changed: " + pat)
    # EquipmentSlotGroup.bySlot
    esg = src.text("world/entity/EquipmentSlotGroup.java")
    by_slot = {m.group(1): m.group(2).lower() for m in re.finditer(r"case ([A-Z]+) -> ([A-Z]+);", esg)}

    def armor_mods(mat, atype):
        slot, tname = armor_types[atype]
        group = by_slot[slot]
        mid = "minecraft:armor." + tname
        m = materials[mat]
        out = [
            (attr_ids["ARMOR"], mid, float(m["defense"].get(atype, 0)), "add_value", group),
            (attr_ids["ARMOR_TOUGHNESS"], mid, m["toughness"], "add_value", group),
        ]
        if m["kb"] > 0.0:
            out.append((attr_ids["KNOCKBACK_RESISTANCE"], mid, m["kb"], "add_value", group))
        return slot.lower(), out

    # Item.Properties helpers: check the slot / ArmorType they use
    item_text = src.text("world/item/Item.java")
    for meth, at in (("wolfArmor", "BODY"), ("horseArmor", "BODY"), ("nautilusArmor", "BODY")):
        mm = re.search(r"public Item\.Properties " + meth + r"\([^)]*\)\s*\{", item_text)
        b = item_text.index("{", mm.start())
        body = item_text[b : match_close(item_text, b)]
        if "material.createAttributes(ArmorType.%s)" % at not in body or "Equippable.builder(EquipmentSlot.%s)" % at not in body:
            raise ValueError("Item.Properties.%s changed" % meth)
    mm = re.search(r"public Item\.Properties humanoidArmor\([^)]*\)\s*\{", item_text)
    b = item_text.index("{", mm.start())
    body = item_text[b : match_close(item_text, b)]
    if "material.createAttributes(type)" not in body or "Equippable.builder(type.getSlot())" not in body:
        raise ValueError("Item.Properties.humanoidArmor changed")

    eq_path = src.path("world/item/equipment/Equippable.java")
    eq_text = src.read(eq_path)

    def equippable_factory_slot(meth):
        mm = re.search(r"public static Equippable " + meth + r"\([^)]*\)\s*\{", eq_text)
        b = eq_text.index("{", mm.start())
        body = eq_text[b : match_close(eq_text, b)]
        sm = re.findall(r"builder\(EquipmentSlot\.([A-Z]+)\)", body)
        if len(sm) != 1:
            raise ValueError("Equippable.%s slot" % meth)
        return sm[0].lower()

    def find_identifier_const(path, name):
        p = path
        while p:
            t = src.read(p)
            m = re.search(r"\bIdentifier " + name + r"\s*=\s*(Identifier\.withDefaultNamespace\([^;]*\));", t)
            if m:
                return default_namespace(m.group(1))
            p = src.superclass(p)
        raise ValueError("cannot resolve Identifier " + name)

    def modifier_from(expr, ctx_path):
        """(id, amount, op) from `new AttributeModifier(...)` or a constant naming one."""
        expr = expr.strip()
        if re.fullmatch(r"[A-Z_]+", expr):
            t = src.read(ctx_path)
            m = re.search(r"\bAttributeModifier " + expr + r"\s*=\s*(new AttributeModifier\([^;]*\));", t)
            if not m:
                raise ValueError("cannot resolve AttributeModifier " + expr)
            expr = m.group(1)
        segs = chain(expr)
        if len(segs) != 1 or segs[0][0] != "new AttributeModifier":
            raise ValueError("not an AttributeModifier: " + expr)
        a = segs[0][1]
        if a[0].startswith("Identifier."):
            mid = default_namespace(a[0])
        else:
            mid = find_identifier_const(ctx_path, a[0].strip())
        amount = parse_java_number(a[1])[0]
        op = re.fullmatch(r"AttributeModifier\.Operation\.([A-Z_]+)", a[2]).group(1).lower()
        return mid, amount, op

    def item_attribute_modifiers(expr, ctx_path):
        """Evaluate an `ItemAttributeModifiers.builder().add(...)...build()` chain."""
        segs = chain(expr)
        if [s[0] for s in segs[:2]] != ["ItemAttributeModifiers", "builder"]:
            raise ValueError("not an ItemAttributeModifiers builder: " + expr)
        out = []
        for meth, args in segs[2:]:
            if meth == "build":
                continue
            if meth != "add":
                raise ValueError("unexpected %s in ItemAttributeModifiers" % meth)
            attr = attr_ids[re.fullmatch(r"Attributes\.([A-Z_]+)", args[0]).group(1)]
            mid, amount, op = modifier_from(args[1], ctx_path)
            group = re.fullmatch(r"EquipmentSlotGroup\.([A-Z]+)", args[2]).group(1).lower()
            out.append((attr, mid, amount, op, group))
        return out

    def static_attrs_method(cls, meth):
        cpath = src.resolve_class(cls, ipath)
        t = src.read(cpath)
        mm = re.search(r"static ItemAttributeModifiers " + meth + r"\(\s*\)\s*\{", t)
        b = t.index("{", mm.start())
        body = t[b + 1 : match_close(t, b)]
        stmts = [s for s in split_top(body, ";") if s]
        if len(stmts) != 1 or not stmts[0].startswith("return "):
            raise ValueError("unexpected body for %s.%s" % (cls, meth))
        return item_attribute_modifiers(stmts[0][len("return ") :], cpath)

    # Waypoint.addHideAttribute(p)
    wp_path = src.path("world/waypoints/Waypoint.java")
    wp_text = src.read(wp_path)
    mm = re.search(r"static Item\.Properties addHideAttribute\([^)]*\)\s*\{", wp_text)
    b = wp_text.index("{", mm.start())
    wbody = wp_text[b + 1 : match_close(wp_text, b)].strip()
    wm = re.fullmatch(r"return properties\.component\(\s*DataComponents\.ATTRIBUTE_MODIFIERS,\s*(.*)\);", wbody, re.S)
    hide_mods = item_attribute_modifiers(wm.group(1), wp_path)

    call_re = re.compile(
        r"\.(humanoidArmor|wolfArmor|horseArmor|nautilusArmor|equippable|equippableUnswappable|attributes)\("
        r"|\.(?:delayedC|c)omponent\(\s*DataComponents\.(EQUIPPABLE|ATTRIBUTE_MODIFIERS)\s*,"
        r"|Waypoint\.addHideAttribute\("
    )

    gear = []
    for name, init in field_initializers(text, r"(?:Item|ColorCollection<Item>)"):
        hits = list(call_re.finditer(init))
        if not hits:
            continue
        # item ids
        first = chain(init)
        hname, hargs = next(s for s in first if s[1] is not None)
        key = hargs[0].strip()
        if hname in ("registerItem", "registerBlock"):
            km = re.fullmatch(r"(ItemIds|BlockItemIds)\.([A-Z0-9_]+)", key)
            ids = [(item_ids if km.group(1) == "ItemIds" else block_item_ids)[km.group(2)]]
        elif hname in ("registerItems", "registerBlockItems"):
            ids = colored[key]
        else:
            raise ValueError("Items.%s: unknown registration %s" % (name, hname))
        slot = None
        mods = None
        n_eq = n_attr = 0
        for h in hits:
            if h.group(0).startswith("Waypoint"):
                mods = list(hide_mods)
                n_attr += 1
                continue
            if h.group(2):
                comp = h.group(2)
                ob = h.end() - 1
                while init[ob] != "(":
                    ob -= 1
                args = split_args(init[ob + 1 : match_close(init, ob)])
                val = args[1]
                if comp == "EQUIPPABLE":
                    n_eq += 1
                    vm2 = re.match(r"Equippable\.builder\(EquipmentSlot\.([A-Z]+)\)", val)
                    if vm2:
                        slot = vm2.group(1).lower()
                    else:
                        fm = re.match(r"(?:\w+ -> )?Equippable(?:\.|::)(\w+)", val)
                        slot = equippable_factory_slot(fm.group(1))
                else:
                    n_attr += 1
                    raise ValueError("Items.%s: direct ATTRIBUTE_MODIFIERS component not handled" % name)
                continue
            meth = h.group(1)
            ob = h.end() - 1
            args = split_args(init[ob + 1 : match_close(init, ob)])
            if meth == "humanoidArmor":
                mat = re.fullmatch(r"ArmorMaterials\.([A-Z_]+)", args[0]).group(1)
                at = re.fullmatch(r"ArmorType\.([A-Z]+)", args[1]).group(1)
                slot, mods = armor_mods(mat, at)
                n_eq += 1
                n_attr += 1
            elif meth in ("wolfArmor", "horseArmor", "nautilusArmor"):
                mat = re.fullmatch(r"ArmorMaterials\.([A-Z_]+)", args[0]).group(1)
                slot, mods = armor_mods(mat, "BODY")
                n_eq += 1
                n_attr += 1
            elif meth in ("equippable", "equippableUnswappable"):
                slot = re.fullmatch(r"EquipmentSlot\.([A-Z]+)", args[0]).group(1).lower()
                n_eq += 1
            elif meth == "attributes":
                am2 = re.fullmatch(r"(\w+)\.(\w+)\(\)", args[0])
                if not am2:
                    raise ValueError("Items.%s: attributes(%s)" % (name, args[0]))
                mods = static_attrs_method(am2.group(1), am2.group(2))
                n_attr += 1
        if n_eq > 1 or n_attr > 1:
            raise ValueError("Items.%s sets EQUIPPABLE/ATTRIBUTE_MODIFIERS more than once" % name)
        if slot is None:
            # Not equippable, but carries attribute modifiers (held weapons):
            # every modifier must be for the main hand.
            groups = {m[4] for m in mods}
            if groups != {"mainhand"}:
                raise ValueError("Items.%s: attributes without EQUIPPABLE in %s" % (name, groups))
            slot = "mainhand"
        for iid in ids:
            gear.append(dict(item=iid, slot=slot, mods=mods or []))
    return gear


# --------------------------------------------------------------------------
# Output


def fmt_points(pts):
    return "&[" + ", ".join("[%s, %s, %s]" % tuple(rust_f64(c) for c in p) for p in pts) + "]"


def emit(types, attrs, entity_tags, damage_tags, effects, gear):
    L = []
    w = L.append
    w("//! Game data tables, generated by `gen_tables.py` from the decompiled game source. Do not edit by hand;")
    w("//! rerun `python -I gen_tables.py <src/net/minecraft>` instead.")
    w("//!")
    w("//! - `TYPES`: `EntityTypes` (with `EntityType.Builder`, `EntityDimensions`, `EntityAttachments`),")
    w("//!   and the default attributes from `DefaultAttributes` and each class's `createAttributes`.")
    w("//! - `ATTRIBUTES`: `Attributes`.")
    w("//! - `ENTITY_TAGS`: `EntityTypeTagsProvider`.")
    w("//! - `DAMAGE_TAGS`: `DamageTypeTagsProvider`.")
    w("//! - `EFFECTS`: `MobEffects`.")
    w("//! - `GEAR`: `ArmorMaterials`, `ArmorMaterial`, `ArmorType`, `Item.Properties` and `Items`.")
    w("")
    w("/// One entity type, as `EntityTypes` builds it.")
    w("#[allow(dead_code)]")
    w("pub(crate) struct TypeInfo {")
    w("    pub id: &'static str,")
    w("    pub width: f32,")
    w("    pub height: f32,")
    w("    pub eye_height: f32,")
    w("    pub fixed: bool,")
    w("    pub fire_immune: bool,")
    w("    pub no_loot_table: bool,")
    w("    /// `EntityAttachment.PASSENGER` points, or the fallback `(0, height, 0)` when none are given.")
    w("    pub passengers: &'static [[f64; 3]],")
    w("    /// `EntityAttachment.VEHICLE` points, or the fallback `(0, 0, 0)`.")
    w("    pub vehicle: &'static [[f64; 3]],")
    w("    /// The default attributes from `DefaultAttributes.SUPPLIERS` (only for types listed there; empty otherwise),")
    w("    /// each attribute id with its base value, in the order the builder adds them.")
    w("    pub attributes: &'static [(&'static str, f64)],")
    w("}")
    w("")
    w("/// Every entity type in `EntityTypes`, in source order.")
    w("#[allow(dead_code)]")
    w("pub(crate) static TYPES: &[TypeInfo] = &[")
    for t in types:
        w("    TypeInfo {")
        w("        id: %s," % rust_str(t["id"]))
        w("        width: %s," % rust_f32(t["width"]))
        w("        height: %s," % rust_f32(t["height"]))
        w("        eye_height: %s," % rust_f32(t["eye"]))
        w("        fixed: %s," % ("true" if t["fixed"] else "false"))
        w("        fire_immune: %s," % ("true" if t["fire_immune"] else "false"))
        w("        no_loot_table: %s," % ("true" if t["no_loot"] else "false"))
        w("        passengers: %s," % fmt_points(t["passengers"]))
        w("        vehicle: %s," % fmt_points(t["vehicle"]))
        if t["attributes"]:
            w("        attributes: &[")
            for aid, v in t["attributes"]:
                w("            (%s, %s)," % (rust_str(aid), rust_f64(v)))
            w("        ],")
        else:
            w("        attributes: &[],")
        w("    },")
    w("];")
    w("")
    w("/// An attribute of `Attributes`, in registration order.")
    w("#[allow(dead_code)]")
    w("pub(crate) struct AttributeInfo {")
    w("    pub id: &'static str,")
    w("    pub default: f64,")
    w("    pub min: f64,")
    w("    pub max: f64,")
    w("}")
    w("")
    w("#[allow(dead_code)]")
    w("pub(crate) static ATTRIBUTES: &[AttributeInfo] = &[")
    for _c, aid, d, lo, hi in attrs:
        w("    AttributeInfo { id: %s, default: %s, min: %s, max: %s }," % (rust_str(aid), rust_f64(d), rust_f64(lo), rust_f64(hi)))
    w("];")
    w("")
    for doc, name, tags in (
        ("Entity type tags from `EntityTypeTagsProvider`, each with every type it holds, nested tags resolved.", "ENTITY_TAGS", entity_tags),
        ("Damage type tags from `DamageTypeTagsProvider`, nested tags resolved.", "DAMAGE_TAGS", damage_tags),
    ):
        w("/// " + doc)
        w("#[allow(dead_code)]")
        w("pub(crate) static %s: &[(&str, &[&str])] = &[" % name)
        for tid, members in tags:
            w("    (")
            w("        %s," % rust_str(tid))
            w("        &[")
            for m in members:
                w("            %s," % rust_str(m))
            w("        ],")
            w("    ),")
        w("];")
        w("")
    w("/// A mob effect of `MobEffects`, in registration order.")
    w("#[allow(dead_code)]")
    w("pub(crate) struct EffectInfo {")
    w("    pub id: &'static str,")
    w("    /// `MobEffectCategory`: \"beneficial\", \"harmful\" or \"neutral\".")
    w("    pub category: &'static str,")
    w("    /// Whether its class is an `InstantaneousMobEffect`.")
    w("    pub instantaneous: bool,")
    w("    /// The class that makes it; for `HealOrHarmMobEffect`, \"HealOrHarmMobEffect:harm\" or \":heal\".")
    w("    pub class: &'static str,")
    w("    /// `addAttributeModifier(attribute, id, amount, operation)`: attribute id, modifier id, amount per level, operation.")
    w("    pub modifiers: &'static [(&'static str, &'static str, f64, &'static str)],")
    w("}")
    w("")
    w("#[allow(dead_code)]")
    w("pub(crate) static EFFECTS: &[EffectInfo] = &[")
    for e in effects:
        w("    EffectInfo {")
        w("        id: %s," % rust_str(e["id"]))
        w("        category: %s," % rust_str(e["category"]))
        w("        instantaneous: %s," % ("true" if e["inst"] else "false"))
        w("        class: %s," % rust_str(e["cls"]))
        if e["mods"]:
            w("        modifiers: &[")
            for a, mid, amt, op in e["mods"]:
                w("            (%s, %s, %s, %s)," % (rust_str(a), rust_str(mid), rust_f64(amt), rust_str(op)))
            w("        ],")
        else:
            w("        modifiers: &[],")
        w("    },")
    w("];")
    w("")
    w("/// The attribute modifiers and equipment slot an item carries by default (armor and other equippable items,")
    w("/// plus the items in `Items` that are given attribute modifiers directly). Slot is the `EquipmentSlot` name in")
    w("/// lowercase; items with modifiers but no `EQUIPPABLE` component (mace, trident) get \"mainhand\".")
    w("#[allow(dead_code)]")
    w("pub(crate) struct ItemGear {")
    w("    pub item: &'static str,")
    w("    pub slot: &'static str,")
    w("    /// Each modifier: attribute id, modifier id, amount, operation, and the `EquipmentSlotGroup` it applies in.")
    w("    pub modifiers: &'static [(&'static str, &'static str, f64, &'static str, &'static str)],")
    w("}")
    w("")
    w("#[allow(dead_code)]")
    w("pub(crate) static GEAR: &[ItemGear] = &[")
    for g in gear:
        w("    ItemGear {")
        w("        item: %s," % rust_str(g["item"]))
        w("        slot: %s," % rust_str(g["slot"]))
        if g["mods"]:
            w("        modifiers: &[")
            for a, mid, amt, op, grp in g["mods"]:
                w("            (%s, %s, %s, %s, %s)," % (rust_str(a), rust_str(mid), rust_f64(amt), rust_str(op), rust_str(grp)))
            w("        ],")
        else:
            w("        modifiers: &[],")
        w("    },")
    w("];")
    return "\n".join(L) + "\n"


def main(argv):
    if len(argv) < 2:
        sys.stderr.write(__doc__)
        return 2
    src = Source(argv[1])
    out = argv[2] if len(argv) > 2 else os.path.join(os.path.dirname(os.path.abspath(__file__)), "tables.rs")

    attrs = load_attributes(src)
    attr_ids = {c: i for c, i, _d, _a, _b in attrs}
    types = load_entity_types(src)
    n_sup = load_default_attributes(src, types, attrs)
    entity_ids = simple_ids(src.text("world/entity/EntityTypeIds.java"), "create")
    entity_tags = load_tags(
        src, "data/tags/EntityTypeTagsProvider.java", "tags/EntityTypeTags.java", "EntityTypeTags", entity_ids, "EntityTypeIds"
    )
    dmg_ids = {
        m.group(1): "minecraft:" + m.group(2)
        for m in re.finditer(
            r'\b([A-Z][A-Z0-9_]*)\s*=\s*ResourceKey\.create\(Registries\.DAMAGE_TYPE,\s*Identifier\.withDefaultNamespace\("([a-z0-9_]+)"\)\)',
            src.text("world/damagesource/DamageTypes.java"),
        )
    }
    damage_tags = load_tags(
        src, "data/tags/DamageTypeTagsProvider.java", "tags/DamageTypeTags.java", "DamageTypeTags", dmg_ids, "DamageTypes"
    )
    effects = load_effects(src, attr_ids)
    gear = load_gear(src, attr_ids)

    rs = emit(types, attrs, entity_tags, damage_tags, effects, gear)
    with open(out, "w", encoding="utf-8", newline="\n") as f:
        f.write(rs)
    # Lay the file out like the rest of the crate (rustfmt picks up the repo's
    # rustfmt.toml from the file's directory upwards).
    try:
        subprocess.run(["rustfmt", "--edition", "2024", out], check=True)
    except (OSError, subprocess.CalledProcessError) as e:
        sys.stderr.write("warning: rustfmt failed (%s); the output is valid but not formatted\n" % e)
    sys.stderr.write(
        "types %d (with attributes %d), attributes %d, entity tags %d, damage tags %d, effects %d, gear %d\n"
        % (len(types), n_sup, len(attrs), len(entity_tags), len(damage_tags), len(effects), len(gear))
    )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
