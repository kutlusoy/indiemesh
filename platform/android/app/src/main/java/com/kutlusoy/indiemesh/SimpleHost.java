package com.kutlusoy.indiemesh;

import android.content.Context;
import android.net.wifi.WifiManager;
import android.os.Handler;
import android.os.HandlerThread;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;

/** Owns the simple mode node of this process (IM-Clients: android): opens it, keeps it ticking and asks it. */
final class SimpleHost {
    /** One answer of the node: ok or err, the note key, its values, and the further lines. */
    static final class Answer {
        final boolean ok;
        final String key;
        final Map<String, String> values = new LinkedHashMap<>();
        final List<String[]> lines = new ArrayList<>();

        Answer(boolean ok, String key) {
            this.ok = ok;
            this.key = key;
        }

        static Answer parse(String text) {
            String[] rows = text.split("\n");
            String[] first = rows.length == 0 ? new String[]{"err"} : rows[0].split("\t", -1);
            boolean ok = first[0].equals("ok");
            Answer answer = new Answer(ok, first.length > 1 ? first[1] : "");
            for (int i = 2; i < first.length; i++) {
                int eq = first[i].indexOf('=');
                if (eq > 0) answer.values.put(first[i].substring(0, eq), first[i].substring(eq + 1));
            }
            for (int i = 1; i < rows.length; i++) answer.lines.add(rows[i].split("\t", -1));
            return answer;
        }

        /** The first line that starts with the given word, or null. */
        String[] line(String word) {
            for (String[] line : lines) if (line.length > 0 && line[0].equals(word)) return line;
            return null;
        }

        String field(String word) {
            String[] line = line(word);
            return line == null || line.length < 2 ? "" : line[1];
        }
    }

    private static SimpleHost instance;

    static synchronized SimpleHost get() {
        if (instance == null) instance = new SimpleHost();
        return instance;
    }

    private final HandlerThread thread = new HandlerThread("indiemesh-simple");
    private final Handler handler;
    private final Runnable tick = new Runnable() {
        @Override public void run() {
            if (!ticking) return;
            NativeBridge.simpleTick(20);
            handler.postDelayed(this, 30);
        }
    };
    private boolean ticking;
    private boolean open;
    private int holders;
    private boolean userPaused;
    private boolean batteryPaused;
    private Runnable listener;
    private WifiManager.MulticastLock multicast;
    private Context appContext;

    private SimpleHost() {
        thread.start();
        handler = new Handler(thread.getLooper());
    }

    static File dir(Context context) {
        File dir = new File(context.getFilesDir(), "indiemesh");
        dir.mkdirs();
        return dir;
    }

    static boolean hasAccount(Context context) {
        File dir = dir(context);
        return new File(dir, "identity.key").exists() || new File(dir, "identity.sealed").exists();
    }

    /**
     * Gives the node the key that seals the identity. Without a working
     * Keystore the identity stays in a plain file; an identity that is
     * sealed already is never opened without its key.
     */
    private static boolean seal(Context context) {
        byte[] key = DataKey.get(context);
        if (key == null) return !DataKey.exists(context) && !new File(dir(context), "identity.sealed").exists();
        int result = NativeBridge.simpleKey(key);
        Arrays.fill(key, (byte) 0);
        return result == 0;
    }

    synchronized boolean open(Context context) {
        if (open) return true;
        if (!seal(context)) return false;
        byte[] path = dir(context).getAbsolutePath().getBytes(StandardCharsets.UTF_8);
        byte[] locale = Locale.getDefault().toLanguageTag().getBytes(StandardCharsets.UTF_8);
        int result = NativeBridge.simpleOpen(path, locale);
        // -2 also means: already open in this process.
        open = result == 0 || result == -2;
        if (open) {
            appContext = context.getApplicationContext();
            WifiManager wifi = (WifiManager) context.getApplicationContext()
                    .getSystemService(Context.WIFI_SERVICE);
            if (wifi != null) {
                multicast = wifi.createMulticastLock("indiemesh");
                multicast.setReferenceCounted(false);
            }
        }
        return open;
    }

    /** Restores an account before the node is opened; the answer is a note. */
    Answer restore(Context context, String code) {
        if (!seal(context)) return new Answer(false, "simple.error.retry");
        byte[] path = dir(context).getAbsolutePath().getBytes(StandardCharsets.UTF_8);
        byte[] secret = code.trim().getBytes(StandardCharsets.UTF_8);
        if (secret.length == 0) return new Answer(false, "simple.restore.wrong");
        byte[] out = new byte[256];
        int n = NativeBridge.simpleRestore(path, secret, out);
        java.util.Arrays.fill(secret, (byte) 0);
        if (n < 0) return new Answer(false, "simple.error.retry");
        return Answer.parse(new String(out, 0, n, StandardCharsets.UTF_8));
    }

    /** Wants the node running; every call needs one `release`. */
    synchronized void hold() {
        holders++;
        refresh();
    }

    synchronized void release() {
        if (holders > 0) holders--;
        refresh();
    }

    /** The person paused the node (home screen or notification). */
    synchronized void setUserPaused(boolean paused) {
        userPaused = paused;
        refresh();
    }

    /** The battery guard paused the node. */
    synchronized void setBatteryPaused(boolean paused) {
        batteryPaused = paused;
        refresh();
    }

    synchronized boolean userPaused() {
        return userPaused;
    }

    synchronized boolean batteryPaused() {
        return batteryPaused;
    }

    synchronized boolean paused() {
        return userPaused || batteryPaused;
    }

    synchronized boolean running() {
        return ticking;
    }

    /** Called after the node started or stopped ticking. */
    synchronized void onChange(Runnable listener) {
        this.listener = listener;
    }

    private void refresh() {
        boolean want = open && holders > 0 && !userPaused && !batteryPaused;
        if (want && !ticking) {
            ticking = true;
            if (multicast != null) {
                try {
                    multicast.acquire();
                } catch (RuntimeException ignored) {
                    // Nearby discovery then does not work; the rest does.
                }
            }
            handler.post(tick);
        } else if (!want && ticking) {
            ticking = false;
            handler.removeCallbacks(tick);
            if (multicast != null && multicast.isHeld()) multicast.release();
        }
        if (appContext != null) Nearby.get(appContext).apply(ticking);
        if (listener != null) listener.run();
    }

    /** Asks the node; fields are joined by tabs. Null when it did not answer. */
    Answer ask(String... fields) {
        String line = String.join("\t", fields);
        byte[] request = line.getBytes(StandardCharsets.UTF_8);
        if (request.length == 0 || request.length > 8192) return null;
        byte[] out = new byte[NativeBridge.SIMPLE_ANSWER_MAX];
        int n = NativeBridge.simpleRequest(request, out);
        if (n < 0) return null;
        return Answer.parse(new String(out, 0, n, StandardCharsets.UTF_8));
    }
}
