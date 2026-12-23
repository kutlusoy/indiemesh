package com.kutlusoy.indiemesh;

import android.content.Context;

import java.util.Map;

/** Texts of the simple mode by catalogue key (IM-Clients: simple mode); no sentence is written in Java. */
final class SimpleText {
    private SimpleText() {}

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
