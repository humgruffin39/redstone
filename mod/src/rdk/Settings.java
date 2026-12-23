package rdk;

import com.google.gson.JsonObject;
import java.lang.reflect.Field;
import java.lang.reflect.Modifier;
import java.util.Locale;
import net.minecraft.server.dedicated.DedicatedServer;
import net.minecraft.world.level.gamerules.GameRule;
import net.minecraft.world.level.gamerules.GameRules;

/**
 * The settings that change how the game behaves, as the running server sees them: game rules, server
 * settings, Carpet rules and mod options. Mods are read by reflection, so none of them is required.
 */
final class Settings {
    /** Classes holding Carpet rules as static fields marked with a {@code Rule} annotation. */
    private static final String[] CARPET = {"carpet.CarpetSettings", "carpetextra.CarpetExtraSettings", "carpettisaddition.CarpetTISAdditionSettings"};

    /** Mod options read through a static {@code get()}: mod id, then class. Only top-level flags and numbers. */
    private static final String[][] OPTIONS = {{"josanism", "com.josanism.config.JosanismConfig"}};

    private Settings() {}

    static JsonObject dump() {
        JsonObject o = new JsonObject();
        o.add("game_rules", gameRules());
        o.addProperty("difficulty", Rdk.level().getDifficulty().getSerializedName());
        o.addProperty("min_y", Rdk.level().getMinY());
        if (Rdk.level().getServer() instanceof DedicatedServer ds) {
            o.addProperty("max_chained_neighbor_updates", ds.getProperties().maxChainedNeighborUpdates);
        }
        o.add("carpet", carpet());
        o.add("options", options());
        return o;
    }

    private static JsonObject gameRules() {
        JsonObject o = new JsonObject();
        GameRules rules = Rdk.level().getGameRules();
        // Rules behind a feature flag that is off are not in the map.
        rules.availableRules().forEach(r -> o.addProperty(r.id(), value(rules, r)));
        return o;
    }

    private static <T> String value(GameRules rules, GameRule<T> r) {
        return r.serialize(rules.get(r));
    }

    private static JsonObject carpet() {
        JsonObject o = new JsonObject();
        for (String name : CARPET) {
            Class<?> c = find(name);
            if (c == null) {
                continue;
            }
            for (Field f : c.getFields()) {
                if (!Modifier.isStatic(f.getModifiers()) || !isRule(f)) {
                    continue;
                }
                try {
                    Object v = f.get(null);
                    String s = String.valueOf(v);
                    o.addProperty(f.getName(), v instanceof Enum<?> ? s.toLowerCase(Locale.ROOT) : s);
                } catch (ReflectiveOperationException ignored) {
                }
            }
        }
        return o;
    }

    private static boolean isRule(Field f) {
        for (var a : f.getAnnotations()) {
            if (a.annotationType().getSimpleName().equals("Rule")) {
                return true;
            }
        }
        return false;
    }

    private static JsonObject options() {
        JsonObject o = new JsonObject();
        for (String[] m : OPTIONS) {
            Class<?> c = find(m[1]);
            if (c == null) {
                continue;
            }
            try {
                Object cfg = c.getMethod("get").invoke(null);
                JsonObject values = new JsonObject();
                for (Field f : c.getFields()) {
                    if (Modifier.isStatic(f.getModifiers())) {
                        continue;
                    }
                    Object v = f.get(cfg);
                    if (v instanceof Boolean b) {
                        values.addProperty(f.getName(), b);
                    } else if (v instanceof Number n) {
                        values.addProperty(f.getName(), n);
                    }
                }
                o.add(m[0], values);
            } catch (ReflectiveOperationException ignored) {
            }
        }
        return o;
    }

    private static Class<?> find(String name) {
        try {
            return Class.forName(name, false, Settings.class.getClassLoader());
        } catch (ClassNotFoundException e) {
            return null;
        }
    }
}
