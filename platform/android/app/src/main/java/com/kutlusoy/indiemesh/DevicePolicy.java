package com.kutlusoy.indiemesh;

import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.os.BatteryManager;
import android.os.Build;
import android.os.PowerManager;

final class DevicePolicy {
    private DevicePolicy() {}

    static int observe(Context context, boolean visible) {
        try {
            int flags = visible ? 2 : 0;
            int battery = -1;
            Intent status = context.registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
            if (status != null) {
                int level = status.getIntExtra(BatteryManager.EXTRA_LEVEL, -1);
                int scale = status.getIntExtra(BatteryManager.EXTRA_SCALE, -1);
                if (level >= 0 && scale > 0 && level <= scale) battery = (int) (100L * level / scale);
                int charge = status.getIntExtra(BatteryManager.EXTRA_STATUS, -1);
                if (charge == BatteryManager.BATTERY_STATUS_CHARGING
                        || charge == BatteryManager.BATTERY_STATUS_FULL) flags |= 1;
            }

            PowerManager power = context.getSystemService(PowerManager.class);
            if (power == null) return unavailable();
            if (power.isPowerSaveMode()) flags |= 16;
            int thermal = Build.VERSION.SDK_INT >= 29 ? power.getCurrentThermalStatus() : -1;

            ConnectivityManager connectivity = context.getSystemService(ConnectivityManager.class);
            if (connectivity == null) return unavailable();
            Network network = connectivity.getActiveNetwork();
            NetworkCapabilities caps = network == null ? null : connectivity.getNetworkCapabilities(network);
            int transport = 0;
            if (caps != null) {
                if (caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) transport = 4;
                else if (caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)) transport = 3;
                else if (caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)) transport = 1;
                else if (caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)) transport = 2;
                else transport = 4;
                if (!caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)) flags |= 4;
                if (Build.VERSION.SDK_INT >= 28
                        && !caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_ROAMING)) flags |= 8;
            }
            if (connectivity.getRestrictBackgroundStatus()
                    == ConnectivityManager.RESTRICT_BACKGROUND_STATUS_ENABLED) flags |= 32;
            return NativeBridge.serviceObserve(battery, thermal, transport, flags);
        } catch (RuntimeException failure) {
            return unavailable();
        }
    }

    private static int unavailable() {
        return NativeBridge.serviceObserve(-1, -1, 0, 0);
    }

    static boolean allowsTransfer(int reason) {
        return reason == 0 || reason == 13;
    }

    static boolean allowsSession(int reason) {
        return allowsTransfer(reason) || reason == 15;
    }

    static String label(int reason) {
        switch (reason) {
            case 0: return "Available";
            case 1: return "Waiting for device state";
            case 2: return "Device state expired";
            case 3: return "Battery state unavailable";
            case 4: return "Low battery";
            case 5: return "High thermal load";
            case 6: return "No active network";
            case 7: return "Network not allowed";
            case 8: return "Metered network blocked";
            case 9: return "Roaming blocked";
            case 10: return "Background transfers disabled";
            case 11: return "Battery saver enabled";
            case 12: return "Data saver enabled";
            case 13: return "Available (thermal status unavailable)";
            case 14: return "Session payload budget exhausted";
            case 15: return "Transfer pacing";
            default: return "Policy unavailable";
        }
    }
}
