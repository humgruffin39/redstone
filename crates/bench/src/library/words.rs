//! Names of machines in English, Japanese and Chinese.

/// Kinds of machines with their names, the first of which is shown in results. Names are in the
/// form [`plain`] gives; those that are not Latin match anywhere in a text.
const THINGS: &[&[&str]] = &[
    &["door", "doorway", "扉", "ドア", "活塞门", "暗门", "铁门", "自动门"],
    &["trapdoor", "floor door", "ground door", "hatch", "床扉", "地板门"],
    &["hidden", "secret", "concealed", "flush", "seamless", "隠し", "隐藏", "暗门"],
    &["stair", "staircase", "stairway", "階段", "楼梯"],
    &["entrance", "entry", "入口"],
    &["vault", "金庫", "金库"],
    &[
        "lock",
        "combination",
        "code lock",
        "keypad",
        "password",
        "passcode",
        "digital code",
        "施錠",
        "暗証",
        "錠",
        "密码",
    ],
    &["key", "keycard", "key card", "鍵", "钥匙"],
    &["elevator", "lift", "エレベーター", "昇降機", "电梯"],
    &[
        "item elevator",
        "item lift",
        "dropper elevator",
        "dropper tower",
        "dropper line",
        "アイテムエレベーター",
        "物品电梯",
    ],
    &["bubble column", "bubble", "気泡", "气泡"],
    &["drawbridge", "bridge", "橋", "桥"],
    &["brewer", "brewing", "brew", "potion", "brewery", "醸造", "ポーション", "酿造", "药水"],
    &["minecart", "cart", "トロッコ", "矿车"],
    &["unloader", "unloading", "unload", "荷下ろし", "積み下ろし", "卸货", "拆盒", "卸载机"],
    &["loader", "loading", "load", "packer", "積み込み", "打包", "装盒", "装车"],
    &["station", "駅", "车站"],
    &["rail", "railway", "線路", "铁路"],
    &["boat", "ボート", "船"],
    &["sorter", "sorting", "sort", "item filter", "仕分け", "分類", "分类", "分拣"],
    &["filter", "フィルター", "过滤"],
    &["unstackable", "non stackable", "nonstackable", "スタック不可", "不可堆叠"],
    &["storage", "warehouse", "倉庫", "仓库", "全物品"],
    &["shulker box", "shulker", "box", "シュルカー", "盒子", "潜影盒"],
    &["furnace", "super smelter", "smelter", "smelting", "smelt", "smoker", "かまど", "精錬", "熔炉"],
    &["crafter", "autocrafter", "crafting", "autocrafting", "クラフター", "自動クラフト", "合成"],
    &["farm", "農場", "ファーム", "农场"],
    &["sugar cane", "sugarcane", "cane", "サトウキビ", "甘蔗"],
    &["bamboo", "竹"],
    &["kelp", "コンブ", "海带"],
    &["cactus", "cacti", "サボテン", "仙人掌"],
    &["wheat", "小麦"],
    &["crop", "carrot", "potato", "beetroot", "作物", "农作物"],
    &["pumpkin", "カボチャ", "南瓜"],
    &["melon", "watermelon", "スイカ", "西瓜"],
    &["nether wart", "ネザーウォート", "地狱疣"],
    &["tree", "wood", "sapling", "木材", "樹", "树"],
    &["mushroom", "キノコ", "蘑菇"],
    &["flower", "花"],
    &["moss", "苔"],
    &["bone meal", "bonemeal", "骨粉"],
    &["composter", "堆肥"],
    &["chicken", "egg", "ニワトリ", "鶏", "鸡"],
    &["cooker", "cooked", "cooking", "roaster", "焼き鳥", "烤鸡"],
    &["cow", "pig", "sheep", "牛", "羊", "豚"],
    &["wool", "羊毛"],
    &["bee", "honey", "honeycomb", "ハチミツ", "ミツバチ", "蜂"],
    &["fish", "fishing", "釣り", "钓鱼"],
    &["villager", "村人", "村民"],
    &["breeder", "breeding", "繁殖"],
    &["trading", "trade", "交易"],
    &["iron", "golem", "鉄", "刷铁", "铁傀儡"],
    &["gold", "zombified piglin", "zombie pigman", "金 ゾンビ", "猪人"],
    &["bartering", "piglin", "ピグリン", "猪灵"],
    &["raid", "pillager", "襲撃", "袭击"],
    &["creeper", "クリーパー", "苦力怕"],
    &["mob", "monster", "spawner", "モンスター", "モブ", "刷怪"],
    &["slime", "スライム", "史莱姆"],
    &["enderman", "エンダーマン", "末影人"],
    &["wither", "ウィザー", "凋灵"],
    &["guardian", "ガーディアン", "守卫者"],
    &["cobblestone", "cobble", "stone", "丸石", "刷石"],
    &["concrete", "コンクリート", "混凝土"],
    &["obsidian", "黒曜石", "黑曜石"],
    &["ice", "氷", "冰"],
    &["snow", "雪"],
    &["basalt", "玄武岩"],
    &["lava", "溶岩", "岩浆"],
    &["sand", "sand duper", "砂", "刷沙"],
    &["duper", "duplicator", "dupe", "増殖", "复制"],
    &["tnt", "cannon", "爆", "炮"],
    &["world eater", "quarry", "tunnel bore", "掘削", "盾构"],
    &["flying machine", "flyer", "flying", "engine", "フライングマシン", "飛行装置", "飞行器"],
    &["clock", "timer", "クロック", "時計", "タイマー", "时钟", "高频"],
    &["flip flop", "flipflop", "tff", "toggle", "フリップフロップ", "トグル", "触发器"],
    &["latch", "memory cell", "ラッチ", "锁存器"],
    &["pulse", "パルス", "脉冲"],
    &["extender", "延長", "延长"],
    &["monostable", "pulse limiter", "limiter", "短縮"],
    &["random", "randomizer", "randomiser", "rng", "dice", "乱数", "ランダム", "随机"],
    &["counter", "カウンター", "计数"],
    &["adder", "alu", "加算", "加法器"],
    &["display", "seven segment", "ディスプレイ", "显示"],
    &["trap", "罠", "陷阱"],
    &["chunk loader", "chunk loading", "チャンクローダー", "区块加载"],
    &["portal", "ポータル", "传送门"],
    &["pearl", "stasis", "パール", "珍珠"],
    &["dispenser", "ディスペンサー", "发射器"],
    &["dropper", "ドロッパー", "投掷器"],
    &["hopper", "ホッパー", "漏斗"],
    &["comparator", "コンパレーター", "比较器"],
    &["observer", "オブザーバー", "侦测器"],
    &["light", "lamp", "照明", "ランプ", "灯"],
    &["piston", "ピストン", "活塞"],
];

/// Words that do not distinguish designs.
const IDLE: &[&str] = &[
    "a",
    "an",
    "the",
    "for",
    "with",
    "of",
    "and",
    "or",
    "to",
    "in",
    "on",
    "by",
    "from",
    "that",
    "which",
    "is",
    "it",
    "my",
    "automatic",
    "auto",
    "automated",
    "fully",
    "simple",
    "design",
    "machine",
    "build",
    "schematic",
    "minecraft",
    "redstone",
    "player",
    "long",
    "delay",
    "upward",
    "up",
    "generator",
    "number",
    "bank",
    "system",
    "java",
    "small",
    "compact",
    "good",
    "best",
    "item",
    "array",
    "timer",
];

/// An index into [`THINGS`].
pub type Thing = usize;

pub fn name(t: Thing) -> &'static str {
    THINGS[t][0]
}

/// Latin names match whole words only.
fn latin(name: &str) -> bool {
    name.is_ascii()
}

/// A text as words with one space around each: lower case, without signs, and singular.
pub fn plain(text: &str) -> String {
    let mut out = String::from(" ");
    let mut word = String::new();
    let end = |word: &mut String, out: &mut String| {
        if !word.is_empty() {
            // `boxes`, `doors`, but not `glass` or `cactus`.
            let kept = !word.is_ascii() || word.len() < 4 || ["ss", "us", "is"].iter().any(|e| word.ends_with(e));
            if let Some(one) =
                word.strip_suffix("xes").map(|w| format!("{w}x")).or(word.strip_suffix('s').map(str::to_string))
                && !kept
            {
                *word = one;
            }
            out.push_str(word);
            out.push(' ');
            word.clear();
        }
    };
    let mut before = ' ';
    for c in text.chars().map(|c| if c == '×' { 'x' } else { c }) {
        // `AutoBrewer` is two words.
        if c.is_ascii_uppercase() && before.is_ascii_lowercase() || c.is_ascii() != before.is_ascii() {
            end(&mut word, &mut out);
        }
        match c.is_alphanumeric() {
            true => word.extend(c.to_lowercase()),
            false => end(&mut word, &mut out),
        }
        before = c;
    }
    end(&mut word, &mut out);
    out
}

/// `text` must be in the form [`plain`] gives.
pub fn things(text: &str) -> Vec<Thing> {
    let named = |n: &&&str| if latin(n) { text.contains(&format!(" {n} ")) } else { text.contains(**n) };
    (0..THINGS.len()).filter(|t| THINGS[*t].iter().any(|n| named(&n))).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub enum Term {
    Thing(Thing),
    Word(String),
    /// An opening or a grid, such as `3x3`.
    Size(u32, u32),
}

impl Term {
    pub fn name(&self) -> String {
        match self {
            Term::Thing(t) => name(*t).to_string(),
            Term::Word(w) => w.clone(),
            Term::Size(a, b) => format!("{a}x{b}"),
        }
    }
}

pub fn size(word: &str) -> Option<(u32, u32)> {
    let (a, b) = word.split_once('x')?;
    let n = |s: &str| s.parse().ok().filter(|n| (1..100).contains(n));
    Some((n(a)?, n(b)?))
}

/// Longer names match first, so that a part of one is not taken for another.
pub fn terms(query: &str) -> Vec<Term> {
    let mut left = plain(query);
    let mut out = Vec::new();
    let mut names: Vec<(Thing, &str)> =
        THINGS.iter().enumerate().flat_map(|(t, names)| names.iter().map(move |n| (t, *n))).collect();
    names.sort_by_key(|(_, n)| std::cmp::Reverse(n.chars().count()));
    for (t, n) in names {
        let (find, put) = if latin(n) { (format!(" {n} "), "  ") } else { (n.to_string(), " ") };
        if left.contains(&find) {
            left = left.replace(&find, put);
            if !out.contains(&Term::Thing(t)) {
                out.push(Term::Thing(t));
            }
        }
    }
    for w in left.split_whitespace() {
        let term = match size(w) {
            Some((a, b)) => Term::Size(a, b),
            // What is left of Japanese and Chinese is mostly grammar.
            None if IDLE.contains(&w) || !w.is_ascii() => continue,
            None => Term::Word(w.to_string()),
        };
        if !out.contains(&term) {
            out.push(term);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_the_same_things_in_every_language() {
        let of = |q: &str| {
            let mut t: Vec<String> = terms(q)
                .into_iter()
                .map(|t| match t {
                    Term::Thing(t) => name(t).to_string(),
                    Term::Word(w) => format!("'{w}'"),
                    Term::Size(a, b) => format!("{a}x{b}"),
                })
                .collect();
            t.sort();
            t.join(" ")
        };
        assert_eq!(of("2×2 hidden piston doors"), "2x2 door hidden piston");
        assert_eq!(of("隠し扉 2x2"), "2x2 door hidden");
        assert_eq!(of("自動醸造機"), of("an automatic brewer"));
        assert_eq!(of("トロッコの荷下ろし"), of("minecart unloading"));
        assert_eq!(of("AutoBrewer for frogs"), "'frog' brewer");
    }

    #[test]
    fn every_name_is_written_as_texts_are_read() {
        for n in THINGS.iter().flat_map(|t| t.iter()).chain(IDLE) {
            assert_eq!(plain(n).trim(), *n);
        }
    }
}
