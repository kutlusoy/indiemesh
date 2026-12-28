package com.kutlusoy.indiemesh;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.ServiceInfo;
import android.graphics.drawable.Icon;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.os.BatteryManager;
import android.os.Build;
import android.os.IBinder;
import android.os.PowerManager;

import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;

/**
 * Keeps the node running while the app is closed, when the user switched that on
 * (IM-Clients: android). The notification always shows the state and offers Pause and
 * Stop. The battery guard pauses the node on a low battery and in power saving mode;
 * the watch restarts a node that is not running although it should.
 */
public final class SimpleService extends Service {
    static final String PAUSE = "com.kutlusoy.indiemesh.PAUSE";
    static final String RESUME = "com.kutlusoy.indiemesh.RESUME";
    static final String STOP = "com.kutlusoy.indiemesh.STOP";
    private static final String CHANNEL = "simple";
    private static final int ID = 7;
    private static final String ALERTS = "alerts";
    private static final int ALERT_ID = 8;
    private static final int LOW = 15;
    private static final int OK = 25;
    private static final long WATCH_SECONDS = 15;

    private boolean holding;
    private ScheduledExecutorService watch;
    private final BroadcastReceiver power = new BroadcastReceiver() {
        @Override public void onReceive(Context context, Intent intent) {
            guard();
        }
    };

    static void start(Context context) {
        context.startForegroundService(new Intent(context, SimpleService.class));
    }

    static void stop(Context context) {
        context.stopService(new Intent(context, SimpleService.class));
    }

    @Override protected void attachBaseContext(android.content.Context base) {
        super.attachBaseContext(SimpleText.localized(base));
    }

    @Override public int onStartCommand(Intent intent, int flags, int startId) {
        String action = intent == null ? null : intent.getAction();
        if (STOP.equals(action)) {
            quit();
            return START_NOT_STICKY;
        }
        SimpleHost host = SimpleHost.get();
        if (PAUSE.equals(action)) host.setUserPaused(true);
        if (RESUME.equals(action)) host.setUserPaused(false);
        NotificationManager manager = getSystemService(NotificationManager.class);
        manager.createNotificationChannel(new NotificationChannel(
                CHANNEL, SimpleText.get(this, "simple.settings.background"),
                NotificationManager.IMPORTANCE_LOW));
        Notification notification = notification(SimpleText.get(this, "simple.settings.background"), "");
        if (Build.VERSION.SDK_INT >= 34) {
            startForeground(ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE);
        } else {
            startForeground(ID, notification);
        }
        if (host.open(this) && !holding) {
            holding = true;
            host.hold();
        }
        if (watch == null) {
            registerReceiver(power, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
            registerReceiver(power, new IntentFilter(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED));
            host.onChange(() -> {
                if (watch != null) watch.execute(this::show);
            });
            watch = Executors.newSingleThreadScheduledExecutor();
            watch.scheduleWithFixedDelay(this::supervise, 0, WATCH_SECONDS, TimeUnit.SECONDS);
        }
        guard();
        return START_STICKY;
    }

    private long lastDynDns;
    private boolean lowBattery;
    private boolean localOnly;
    private boolean hot;
    private String why = "simple.service.paused_battery";
    private PowerManager.WakeLock awake;

    /** Pauses on a low battery, when too hot and on mobile data (if chosen); resumes when that is over. */
    private synchronized void guard() {
        SimpleHost host = SimpleHost.get();
        android.content.SharedPreferences prefs = getSharedPreferences("simple", MODE_PRIVATE);
        boolean wifiOnly = prefs.getBoolean("wifi_only", false) && onMobileData();
        // With direct links on, only the links to the internet stop; people nearby stay reachable.
        boolean spare = wifiOnly && prefs.getBoolean("nearby", false);
        if (spare != localOnly && host.running()) {
            SimpleHost.Answer done = host.ask("local-only", spare ? "1" : "0");
            if (done != null && done.ok) localOnly = spare;
        }
        if (wifiOnly && !spare) {
            why = "simple.service.paused_wifi";
            host.setBatteryPaused(true);
            return;
        }
        Intent battery = registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
        if (!prefs.getBoolean("guard", true) || battery == null) {
            lowBattery = false;
            hot = false;
            host.setBatteryPaused(false);
            return;
        }
        int scale = Math.max(1, battery.getIntExtra(BatteryManager.EXTRA_SCALE, 100));
        int level = battery.getIntExtra(BatteryManager.EXTRA_LEVEL, 100) * 100 / scale;
        boolean charging = battery.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) != 0;
        PowerManager power = getSystemService(PowerManager.class);
        boolean saver = power.isPowerSaveMode();
        if (!lowBattery) lowBattery = !charging && (level <= LOW || saver);
        else if (charging || (level >= OK && !saver)) lowBattery = false;
        if (Build.VERSION.SDK_INT >= 29) {
            int heat = power.getCurrentThermalStatus();
            if (heat >= PowerManager.THERMAL_STATUS_SEVERE) hot = true;
            else if (heat <= PowerManager.THERMAL_STATUS_LIGHT) hot = false;
        }
        why = hot && !lowBattery ? "simple.service.paused_heat" : "simple.service.paused_battery";
        host.setBatteryPaused(lowBattery || hot);
    }

    /** True when the only network is the mobile one (a Wi-Fi without internet still counts as Wi-Fi). */
    private boolean onMobileData() {
        ConnectivityManager manager = getSystemService(ConnectivityManager.class);
        Network active = manager == null ? null : manager.getActiveNetwork();
        NetworkCapabilities caps = active == null ? null : manager.getNetworkCapabilities(active);
        if (caps == null) return false;
        return caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)
                && !caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)
                && !caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET);
    }

    /** Holds the processor awake while the phone relays for others, if chosen. */
    private void keepAwake() {
        SimpleHost host = SimpleHost.get();
        boolean wanted = false;
        if (getSharedPreferences("simple", MODE_PRIVATE).getBoolean("awake", false)
                && !host.paused() && host.running()) {
            SimpleHost.Answer home = host.ask("home");
            wanted = home != null && "1".equals(home.field("relay"));
        }
        if (wanted && awake == null) {
            awake = getSystemService(PowerManager.class).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "indiemesh:relay");
            awake.setReferenceCounted(false);
            awake.acquire();
        } else if (!wanted && awake != null) {
            if (awake.isHeld()) awake.release();
            awake = null;
        }
    }

    /** Every few seconds: the state in the notification, and a node that stopped is started again. */
    private void supervise() {
        SimpleHost host = SimpleHost.get();
        guard();
        keepAwake();
        if (System.currentTimeMillis() - lastDynDns >= DynDns.EVERY_MS && !SimpleHost.get().paused()) {
            lastDynDns = System.currentTimeMillis();
            DynDns.update(this);
        }
        if (!host.paused() && !host.running()) {
            if (holding) {
                holding = false;
                host.release();
            }
            if (host.open(this)) {
                holding = true;
                host.hold();
            }
        }
        show();
    }

    /** Unread messages of contacts that are not muted at the last look; -1 before the first. A rise makes a sound. */
    private int lastNews = -1;

    /** File offers that wait for a decision at the last look; -1 before the first. A rise makes a sound. */
    private int lastOffers = -1;

    /** Contact requests that wait at the last look; -1 before the first. A rise makes a notification. */
    private int lastRequests = -1;

    private void requestAlert() {
        NotificationManager manager = getSystemService(NotificationManager.class);
        manager.createNotificationChannel(new NotificationChannel(
                ALERTS, SimpleText.get(this, "simple.nav.chats"), NotificationManager.IMPORTANCE_DEFAULT));
        PendingIntent open = PendingIntent.getActivity(this, 1,
                new Intent(this, SimpleActivity.class), PendingIntent.FLAG_IMMUTABLE);
        manager.notify(ALERT_ID + 2, new Notification.Builder(this, ALERTS)
                .setSmallIcon(R.drawable.ic_stat)
                .setContentTitle(getString(R.string.app_name))
                .setContentText(SimpleText.get(this, "simple.request.new"))
                .setContentIntent(open)
                .setAutoCancel(true)
                .build());
    }

    private void offerAlert() {
        NotificationManager manager = getSystemService(NotificationManager.class);
        manager.createNotificationChannel(new NotificationChannel(
                ALERTS, SimpleText.get(this, "simple.nav.chats"), NotificationManager.IMPORTANCE_DEFAULT));
        PendingIntent open = PendingIntent.getActivity(this, 1,
                new Intent(this, SimpleActivity.class), PendingIntent.FLAG_IMMUTABLE);
        manager.notify(ALERT_ID + 1, new Notification.Builder(this, ALERTS)
                .setSmallIcon(R.drawable.ic_stat)
                .setContentTitle(getString(R.string.app_name))
                .setContentText(SimpleText.get(this, "simple.file.offered"))
                .setContentIntent(open)
                .setAutoCancel(true)
                .build());
    }

    private void alert(int news) {
        NotificationManager manager = getSystemService(NotificationManager.class);
        manager.createNotificationChannel(new NotificationChannel(
                ALERTS, SimpleText.get(this, "simple.nav.chats"), NotificationManager.IMPORTANCE_DEFAULT));
        PendingIntent open = PendingIntent.getActivity(this, 1,
                new Intent(this, SimpleActivity.class), PendingIntent.FLAG_IMMUTABLE);
        manager.notify(ALERT_ID, new Notification.Builder(this, ALERTS)
                .setSmallIcon(R.drawable.ic_stat)
                .setContentTitle(getString(R.string.app_name))
                .setContentText(SimpleText.get(this, "simple.chat.new",
                        java.util.Collections.singletonMap("count", String.valueOf(news))))
                .setContentIntent(open)
                .setAutoCancel(true)
                .build());
    }

    private void show() {
        SimpleHost host = SimpleHost.get();
        String line;
        if (host.userPaused()) {
            line = SimpleText.get(this, "simple.service.paused");
        } else if (host.batteryPaused()) {
            line = SimpleText.get(this, why);
        } else {
            SimpleHost.Answer home = host.ask("home");
            line = home == null ? SimpleText.get(this, "simple.error.no_node")
                    : SimpleText.get(this, home.field("status"));
            int news = 0;
            int loud = 0;
            if (home != null) {
                int offers = 0;
                for (String[] row : home.lines) {
                    if (row.length >= 2 && row[0].equals("offers")) {
                        try { offers = Integer.parseInt(row[1]); } catch (NumberFormatException ignored) { }
                    }
                }
                if (lastOffers >= 0 && offers > lastOffers) offerAlert();
                lastOffers = offers;
                int requests = 0;
                for (String[] row : home.lines) {
                    if (row.length >= 4 && row[0].equals("request")) requests++;
                }
                if (lastRequests >= 0 && requests > lastRequests) requestAlert();
                lastRequests = requests;
                for (String[] row : home.lines) {
                    if (row.length >= 3 && row[0].equals("unread")) {
                        try {
                            int n = Integer.parseInt(row[2]);
                            news += n;
                            if (row.length < 4 || !row[3].equals("1")) loud += n;
                        } catch (NumberFormatException ignored) { }
                    }
                }
            }
            if (home != null) {
                if (lastNews >= 0 && loud > lastNews) alert(news);
                lastNews = loud;
            }
            if (news > 0) {
                line = SimpleText.get(this, "simple.chat.new",
                        java.util.Collections.singletonMap("count", String.valueOf(news))) + " \u2022 " + line;
            }
        }
        String counts = "";
        if (!host.userPaused() && !host.batteryPaused()) {
            SimpleHost.Answer network = host.ask("network");
            if (network != null && network.ok) {
                int direct = 0;
                for (String[] row : network.lines) {
                if (row.length >= 2 && row[0].equals("neighbour") && !(row.length >= 4 && row[3].equals("routed"))) direct++;
            }
                java.util.Map<String, String> numbers = new java.util.HashMap<>();
                numbers.put("direct", String.valueOf(direct));
                numbers.put("reachable", network.field("routes").isEmpty() ? "0" : network.field("routes"));
                counts = SimpleText.get(this, "simple.service.counts", numbers);
            }
        }
        getSystemService(NotificationManager.class).notify(ID, notification(line, counts));
    }

    private Notification notification(String line, String counts) {
        SimpleHost host = SimpleHost.get();
        PendingIntent open = PendingIntent.getActivity(this, 0,
                new Intent(this, SimpleActivity.class), PendingIntent.FLAG_IMMUTABLE);
        boolean paused = host.userPaused();
        Notification.Builder builder = new Notification.Builder(this, CHANNEL)
                .setSmallIcon(R.drawable.ic_stat)
                .setContentTitle(getString(R.string.app_name))
                .setContentText(line)
                .setSubText(counts.isEmpty() ? null : counts)
                .setStyle(new Notification.BigTextStyle().bigText(counts.isEmpty() ? line : line + "\n" + counts))
                .setContentIntent(open)
                .setOnlyAlertOnce(true)
                .setOngoing(true);
        builder.addAction(new Notification.Action.Builder(
                Icon.createWithResource(this, paused
                        ? android.R.drawable.ic_media_play : android.R.drawable.ic_media_pause),
                SimpleText.get(this, paused ? "simple.service.resume" : "simple.service.pause"),
                action(paused ? RESUME : PAUSE)).build());
        builder.addAction(new Notification.Action.Builder(
                Icon.createWithResource(this, android.R.drawable.ic_menu_close_clear_cancel),
                SimpleText.get(this, "simple.service.stop"), action(STOP)).build());
        return builder.build();
    }

    private PendingIntent action(String name) {
        Intent intent = new Intent(this, SimpleService.class).setAction(name);
        return PendingIntent.getService(this, name.hashCode(), intent, PendingIntent.FLAG_IMMUTABLE);
    }

    /** Stop: the node and the app end completely. */
    private void quit() {
        getSharedPreferences("simple", MODE_PRIVATE).edit().putBoolean("background", false).apply();
        if (holding) {
            holding = false;
            SimpleHost.get().release();
        }
        stopForeground(STOP_FOREGROUND_REMOVE);
        stopSelf();
        android.os.Process.killProcess(android.os.Process.myPid());
    }

    @Override public void onDestroy() {
        if (watch != null) {
            watch.shutdownNow();
            watch = null;
            SimpleHost.get().onChange(null);
            SimpleHost.get().setBatteryPaused(false);
            try {
                unregisterReceiver(power);
            } catch (IllegalArgumentException ignored) {
                // Already gone.
            }
        }
        if (awake != null) {
            if (awake.isHeld()) awake.release();
            awake = null;
        }
        if (holding) {
            holding = false;
            SimpleHost.get().release();
        }
        super.onDestroy();
    }

    @Override public IBinder onBind(Intent intent) {
        return null;
    }
}
