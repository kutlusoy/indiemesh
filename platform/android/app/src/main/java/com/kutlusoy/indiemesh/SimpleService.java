package com.kutlusoy.indiemesh;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;

/** Keeps the simple mode node running while the app is closed, when the user switched that on. */
public final class SimpleService extends Service {
    private static final String CHANNEL = "simple";
    private static final int ID = 7;
    private boolean holding;

    static void start(Context context) {
        context.startForegroundService(new Intent(context, SimpleService.class));
    }

    static void stop(Context context) {
        context.stopService(new Intent(context, SimpleService.class));
    }

    @Override public int onStartCommand(Intent intent, int flags, int startId) {
        NotificationManager manager = getSystemService(NotificationManager.class);
        manager.createNotificationChannel(new NotificationChannel(
                CHANNEL, SimpleText.get(this, "simple.settings.background"),
                NotificationManager.IMPORTANCE_LOW));
        PendingIntent open = PendingIntent.getActivity(this, 0,
                new Intent(this, SimpleActivity.class), PendingIntent.FLAG_IMMUTABLE);
        Notification notification = new Notification.Builder(this, CHANNEL)
                .setSmallIcon(android.R.drawable.ic_dialog_info)
                .setContentTitle(getString(R.string.app_name))
                .setContentText(SimpleText.get(this, "simple.settings.background"))
                .setContentIntent(open)
                .setOngoing(true)
                .build();
        if (Build.VERSION.SDK_INT >= 34) {
            startForeground(ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE);
        } else {
            startForeground(ID, notification);
        }
        SimpleHost host = SimpleHost.get();
        if (host.open(this) && !holding) {
            holding = true;
            host.hold();
        }
        return START_STICKY;
    }

    @Override public void onDestroy() {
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
