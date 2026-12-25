package com.kutlusoy.indiemesh;

import android.content.Context;
import android.content.SharedPreferences;

import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.regex.Pattern;

/** Calls the saved dynamic DNS update address, so that a name follows this device's public address. */
final class DynDns {
    static final long EVERY_MS = 10 * 60 * 1000L;
    private static final Pattern REFUSED = Pattern.compile(
            "(?is)\\s*(ko|bad|nohost|abuse|911|!yours|notfqdn|dnserr|nochg\\s+!).*");

    private DynDns() { }

    /** One call; the result is kept in the preferences for the expert page. Blocks, so not on the main thread. */
    static void update(Context context) {
        SimpleHost.Answer saved = SimpleHost.get().ask("dyndns");
        String address = saved == null ? "" : saved.field("dyndns");
        if (address.isEmpty()) return;
        boolean ok = false;
        HttpURLConnection connection = null;
        try {
            connection = (HttpURLConnection) new URL(address).openConnection();
            connection.setConnectTimeout(15000);
            connection.setReadTimeout(15000);
            connection.setRequestProperty("User-Agent", "IndieMesh");
            int code = connection.getResponseCode();
            String body = "";
            if (code >= 200 && code < 300) {
                try (InputStream in = connection.getInputStream()) {
                    byte[] head = new byte[128];
                    int n = in.read(head);
                    if (n > 0) body = new String(head, 0, n, StandardCharsets.UTF_8);
                }
                ok = !REFUSED.matcher(body).matches();
            }
        } catch (java.io.IOException | RuntimeException e) {
            ok = false;
        } finally {
            if (connection != null) connection.disconnect();
        }
        SharedPreferences prefs = context.getSharedPreferences("simple", Context.MODE_PRIVATE);
        prefs.edit().putLong("dyndns_at", System.currentTimeMillis()).putBoolean("dyndns_ok", ok).apply();
    }
}
