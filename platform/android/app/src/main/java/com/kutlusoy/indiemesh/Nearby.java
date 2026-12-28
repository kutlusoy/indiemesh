package com.kutlusoy.indiemesh;

import android.Manifest;
import android.content.Context;
import android.content.pm.PackageManager;
import android.os.Build;

import java.util.ArrayList;
import java.util.List;

/**
 * Direct links without a router (IM-Radio: direct links): Wi-Fi Aware and BLE next to the
 * network the phone is in. Off until the person switches it on; it follows the node, so it stops
 * with a pause and starts again on resume. A missing permission or radio turns off only that
 * carrier, never the normal network links.
 */
final class Nearby {
    private static Nearby instance;

    static synchronized Nearby get(Context context) {
        if (instance == null) instance = new Nearby(context.getApplicationContext());
        return instance;
    }

    private final Context context;
    private Aware aware;
    private Ble ble;
    private boolean active;

    private Nearby(Context context) {
        this.context = context;
    }

    static boolean enabled(Context context) {
        return context.getSharedPreferences("simple", Context.MODE_PRIVATE).getBoolean("nearby", false);
    }

    static void setEnabled(Context context, boolean on) {
        context.getSharedPreferences("simple", Context.MODE_PRIVATE).edit().putBoolean("nearby", on).apply();
        get(context).apply(SimpleHost.get().running());
    }

    private static boolean granted(Context context, String permission) {
        return context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED;
    }

    static boolean hasBlePermissions(Context context) {
        if (Build.VERSION.SDK_INT >= 31) {
            return granted(context, Manifest.permission.BLUETOOTH_SCAN)
                    && granted(context, Manifest.permission.BLUETOOTH_ADVERTISE)
                    && granted(context, Manifest.permission.BLUETOOTH_CONNECT);
        }
        return Build.VERSION.SDK_INT < 23 || granted(context, Manifest.permission.ACCESS_FINE_LOCATION);
    }

    static boolean hasAwarePermissions(Context context) {
        if (Build.VERSION.SDK_INT >= 33) return granted(context, Manifest.permission.NEARBY_WIFI_DEVICES);
        return granted(context, Manifest.permission.ACCESS_FINE_LOCATION);
    }

    /** What the screen asks the person for before the switch can work. */
    static String[] missing(Context context) {
        List<String> out = new ArrayList<>();
        if (Build.VERSION.SDK_INT >= 31) {
            for (String p : new String[]{Manifest.permission.BLUETOOTH_SCAN, Manifest.permission.BLUETOOTH_ADVERTISE,
                    Manifest.permission.BLUETOOTH_CONNECT}) {
                if (!granted(context, p)) out.add(p);
            }
        } else if (!granted(context, Manifest.permission.ACCESS_FINE_LOCATION)) {
            out.add(Manifest.permission.ACCESS_FINE_LOCATION);
        }
        if (Build.VERSION.SDK_INT >= 33 && !granted(context, Manifest.permission.NEARBY_WIFI_DEVICES)) {
            out.add(Manifest.permission.NEARBY_WIFI_DEVICES);
        }
        return out.toArray(new String[0]);
    }

    /** The node runs or not; starts and stops the carriers accordingly. */
    synchronized void apply(boolean nodeRunning) {
        boolean want = nodeRunning && enabled(context);
        if (want && !active) {
            active = true;
            if (aware == null) aware = new Aware(context);
            if (ble == null) ble = new Ble(context);
            aware.start();
            ble.start();
        } else if (!want && active) {
            active = false;
            aware.stop();
            ble.stop();
        } else if (want) {
            // A carrier that was off for a missing permission or radio gets another try.
            if (!aware.running()) aware.start();
            if (!ble.running()) ble.start();
        }
    }

    /** `ready`, or why a carrier is not running: unsupported, off, permission, failed. */
    synchronized String awareStatus() {
        if (aware == null) return Aware.supported(context) ? "idle" : "unsupported";
        return aware.running() ? "ready" : aware.status().isEmpty() ? "idle" : aware.status();
    }

    synchronized String bleStatus() {
        if (ble == null) return "idle";
        return ble.running() ? "ready" : ble.status().isEmpty() ? "idle" : ble.status();
    }
}
