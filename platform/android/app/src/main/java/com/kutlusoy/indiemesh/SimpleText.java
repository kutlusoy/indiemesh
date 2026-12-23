package com.kutlusoy.indiemesh;

import android.content.Context;

import java.util.Map;

/** Texts of the simple mode by catalogue key (IM-Clients: simple mode); no sentence is written in Java. */
final class SimpleText {
    private SimpleText() {}

    /** Language codes of the catalogue with the name each is written in. */
    static final String[][] LANGUAGES = {
        {"de", "Deutsch"}, {"en", "English"}, {"es", "Espa\u00f1ol"}, {"fr", "Fran\u00e7ais"},
        {"it", "Italiano"}, {"ja", "\u65e5\u672c\u8a9e"}, {"nl", "Nederlands"}, {"pl", "Polski"},
        {"pt", "Portugu\u00eas"}, {"ru", "\u0420\u0443\u0441\u0441\u043a\u0438\u0439"},
        {"tr", "T\u00fcrk\u00e7e"}, {"zh", "\u4e2d\u6587"}};

    /** The context in the language the person chose in Settings; the system language if none. */
    static Context localized(Context base) {
        String code = base.getSharedPreferences("simple", Context.MODE_PRIVATE).getString("lang", "");
        if (code.isEmpty()) return base;
        java.util.Locale locale = java.util.Locale.forLanguageTag(code);
        android.content.res.Configuration configuration =
                new android.content.res.Configuration(base.getResources().getConfiguration());
        configuration.setLocale(locale);
        return base.createConfigurationContext(configuration);
    }

    static String get(Context context, String key) {
        return get(context, key, null);
    }

    static String get(Context context, String key, Map<String, String> values) {
        String name = key.replace('.', '_');
        int id = context.getResources().getIdentifier(name, "string", context.getPackageName());
        String text = id == 0 ? key : context.getString(id);
        if (values != null) {
            for (Map.Entry<String, String> value : values.entrySet()) {
                text = text.replace("{" + value.getKey() + "}", value.getValue());
            }
        }
        return text;
    }

    static String get(Context context, SimpleHost.Answer note) {
        return get(context, note.key, note.values);
    }
}
