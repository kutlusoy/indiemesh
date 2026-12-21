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
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.SystemClock;
import android.net.ConnectivityManager;
import android.net.Network;

import java.net.InetAddress;
import java.io.IOException;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.Iterator;
import java.util.Map;

import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;

public final class NodeService extends Service {
    private static final String CHANNEL = "node_service";
    private static final String START = "com.kutlusoy.indiemesh.START";
    private static final String STOP = "com.kutlusoy.indiemesh.STOP";
    private static final int NOTIFICATION = 1;

    static final int STOPPED = 0, RUNNING = 1, PAUSING = 2, PAUSED = 3, STOPPING = 4;
    static final int CMD_START = 0, CMD_PAUSE = 1, CMD_RESUME = 2, CMD_STOP = 3;

    // All service commands and submit calls originate on the Android main thread.
    private static volatile NodeService active;
    private static volatile boolean visible;
    private static final AtomicBoolean pending = new AtomicBoolean();
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private final Handler handler = new Handler(Looper.getMainLooper());
    private String shown = "";
    private long observedAt;
    private NearbyDiscovery nearby;
    private static final int MAX_PATHS = PathSnapshot.CAPACITY;
    private final Map<Long, ScopedTcp> tcpPaths = new LinkedHashMap<>();
    private byte[] boundPeer;
    private volatile long tcpGeneration;
    private volatile String tcpStatus = "Disconnected";
    private TcpPlan renewal;

    private static final class TcpPlan {
        final Network network;
        final InetAddress local, remote;
        final int port;
        final byte[] peer;
        final boolean responder, remember, automatic;
        final TcpRetry retry = new TcpRetry();

        TcpPlan(Network network, InetAddress local, InetAddress remote, int port, byte[] peer,
                boolean responder, boolean remember, boolean automatic) {
            this.network = network;
            this.local = local;
            this.remote = remote;
            this.port = port;
            this.peer = peer.clone();
            this.responder = responder;
            this.remember = remember;
            this.automatic = automatic;
        }

        boolean scoped(Context context) {
            try {
                ScopedTcp.requireScope(context, network, local, remote, () -> true);
                return true;
            } catch (IOException | RuntimeException failure) {
                return false;
            }
        }
    }

    static void start(Context context) {
        context.startForegroundService(new Intent(context, NodeService.class).setAction(START));
    }

    static int state() {
        try {
            int state = NativeBridge.serviceState();
            // The native guard may have completed while Java is still releasing its task.
            if (state == STOPPED && (active != null || pending.get())) return STOPPING;
            if (pending.get() && state == PAUSED) return PAUSING;
            return state;
        } catch (LinkageError failure) {
            return -7;
        }
    }

    static void setVisible(boolean value) {
        visible = value;
        if (active != null) {
            active.observePolicy();
            if (!value) {
                active.stopNearby();
                active.revokeTcp();
            }
        }
    }

    private int observePolicy() {
        observedAt = SystemClock.elapsedRealtime();
        try {
            return DevicePolicy.observe(this, visible);
        } catch (LinkageError failure) {
            return -7;
        }
    }

    static int policyReason() {
        try {
            return NativeBridge.servicePolicyReason();
        } catch (LinkageError failure) {
            return -7;
        }
    }

    static boolean busy() {
        return pending.get();
    }

    private boolean canDiscover() {
        return visible && state() == RUNNING && !busy()
                && DevicePolicy.allowsTransfer(policyReason());
    }

    static boolean startNearby(byte[] peer) {
        NodeService owner = active;
        if (Build.VERSION.SDK_INT < 34 || owner == null || !NearbyDiscovery.validPinned(peer)
                || !DevicePolicy.allowsTransfer(owner.observePolicy()) || !owner.canDiscover()) return false;
        owner.stopNearby();
        try {
            NearbyDiscovery candidate = new NearbyDiscovery(owner, peer, owner::canDiscover);
            if (!candidate.start()) return false;
            owner.nearby = candidate;
            return true;
        } catch (RuntimeException failure) {
            return false;
        }
    }

    private void stopNearby() {
        if (nearby != null) {
            nearby.finish("Discovery stopped");
            nearby = null;
        }
    }

    static void stopNearbySearch() {
        if (active != null) active.stopNearby();
    }

    static boolean nearbyRunning() {
        return active != null && active.nearby != null && active.nearby.running();
    }

    static String nearbySummary() {
        if (Build.VERSION.SDK_INT < 34) return "Nearby requires Android 14 or newer.";
        if (active == null || active.nearby == null) return "No discovery running.";
        return active.nearby.summary();
    }

    static String tcpSummary() {
        return active == null ? "Disconnected" : active.tcpStatus;
    }

    static boolean tcpConnected() {
        NodeService owner = active;
        try {
            return owner != null && !busy() && owner.pathCount() > 0
                    && NativeBridge.tcpConnected() == 1;
        } catch (LinkageError failure) {
            return false;
        }
    }

    private synchronized int pathCount() {
        return tcpPaths.size();
    }

    static long[] pathIds() {
        NodeService owner = active;
        if (owner == null) return new long[0];
        synchronized (owner) {
            long[] ids = new long[owner.tcpPaths.size()];
            int index = 0;
            for (long id : owner.tcpPaths.keySet()) ids[index++] = id;
            return ids;
        }
    }

    static String pathSummary() {
        NodeService owner = active;
        if (owner == null) return "";
        synchronized (owner) {
            StringBuilder description = new StringBuilder();
            long[] quality = new long[PathQualitySnapshot.LENGTH];
            boolean valid = false;
            if (!owner.busy() && !owner.tcpPaths.isEmpty()) {
                try {
                    int count = NativeBridge.tcpQuality(quality);
                    valid = PathQualitySnapshot.valid(quality, count, pathIds());
                } catch (LinkageError failure) {
                    valid = false;
                }
            }
            for (Map.Entry<Long, ScopedTcp> entry : owner.tcpPaths.entrySet()) {
                if (description.length() > 0) description.append('\n');
                description.append(entry.getValue().description());
                if (valid) {
                    String metrics = PathQualitySnapshot.describe(quality, entry.getKey());
                    if (!metrics.isEmpty()) description.append('\n').append(metrics);
                }
            }
            return description.toString();
        }
    }

    static boolean closePath(long id) {
        NodeService owner = active;
        return owner != null && owner.retirePath(id);
    }

    private synchronized boolean retirePath(long id) {
        if (busy() || !tcpPaths.containsKey(id)) return false;
        int result;
        try {
            result = NativeBridge.tcpClosePath(id);
        } catch (LinkageError failure) {
            revokeTcp();
            return false;
        }
        if (result != 0 && result != -10) return false;
        closeSocket(tcpPaths.remove(id));
        if (tcpPaths.isEmpty()) {
            renewal = null;
            boundPeer = null;
            tcpStatus = "Disconnected";
        }
        return true;
    }

    static boolean hasNearbyCandidate(byte[] peer) {
        NodeService owner = active;
        return owner != null && owner.nearby != null
                && owner.nearby.firstCandidate(peer) != null;
    }

    static boolean connectNearby(byte[] peer) {
        NodeService owner = active;
        if (owner == null || owner.nearby == null) return false;
        NearbyDiscovery.Candidate candidate = owner.nearby.firstCandidate(peer);
        return candidate != null && owner.openTcp(candidate.network, candidate.local,
                candidate.remote, candidate.port, candidate.peer, false, false, false, false);
    }

    static boolean manualTcp(InetAddress local, InetAddress remote, int port, byte[] peer,
                             boolean responder, boolean advertise, boolean automatic, boolean additional) {
        NodeService owner = active;
        if (owner == null || Build.VERSION.SDK_INT < 34) return false;
        ConnectivityManager manager = owner.getSystemService(ConnectivityManager.class);
        Network network = manager == null ? null : manager.getActiveNetwork();
        if (network == null) return false;
        if (additional) return !advertise && owner.addTcp(network, local, remote, port, peer, responder);
        return owner.openTcp(network, local, remote, port, peer, responder, advertise,
                !advertise, !advertise && automatic);
    }

    private boolean canKeepTcp(long generation) {
        return active == this && tcpGeneration == generation && visible
                && state() == RUNNING && DevicePolicy.allowsSession(policyReason());
    }

    private synchronized void revokeTcp() {
        renewal = null;
        detachTcp();
    }

    private void detachTcp() {
        tcpGeneration++;
        boundPeer = null;
        tcpStatus = "Disconnected";
        try {
            NativeBridge.tcpClose();
        } catch (LinkageError ignored) {
        }
        for (ScopedTcp path : tcpPaths.values()) closeSocket(path);
        tcpPaths.clear();
    }

    private static void closeSocket(ScopedTcp path) {
        if (path == null) return;
        try {
            path.close();
        } catch (IOException ignored) {
        }
    }

    static void disconnectTcp() {
        if (active != null) active.revokeTcp();
    }

    private synchronized boolean installTcp(ScopedTcp opened, long generation, TcpPlan plan,
                                            boolean additional) {
        if (!canKeepTcp(generation) || tcpPaths.size() >= MAX_PATHS
                || (additional && (tcpPaths.isEmpty() || !Arrays.equals(boundPeer, plan.peer)))) {
            return false;
        }
        tcpPaths.put(opened.id, opened);
        boundPeer = plan.peer.clone();
        if (additional) {
            renewal = null;
        } else if (plan.remember) {
            renewal = plan;
            plan.retry.connected();
        }
        tcpStatus = "Authenticated TCP connected (" + tcpPaths.size() + " paths)";
        return true;
    }

    private boolean openTcp(Network network, InetAddress local, InetAddress remote,
                            int port, byte[] peer, boolean responder, boolean advertise,
                            boolean remember, boolean automatic) {
        if (Build.VERSION.SDK_INT < 34 || !NearbyDiscovery.validPinned(peer) || busy()
                || !visible || state() != RUNNING || !DevicePolicy.allowsTransfer(observePolicy())) {
            return false;
        }
        TcpPlan plan = new TcpPlan(network, local, remote, port, peer, responder, remember, automatic);
        if (!plan.scoped(this)) return false;
        revokeTcp();
        return attemptTcp(plan, advertise, false);
    }

    private synchronized boolean addTcp(Network network, InetAddress local, InetAddress remote,
                                        int port, byte[] peer, boolean responder) {
        if (!tcpConnected() || tcpPaths.size() >= MAX_PATHS || !Arrays.equals(boundPeer, peer)
                || !DevicePolicy.allowsTransfer(observePolicy())) return false;
        TcpPlan plan = new TcpPlan(network, local, remote, port, peer, responder, false, false);
        if (!plan.scoped(this)) return false;
        return attemptTcp(plan, false, true);
    }

    private boolean attemptTcp(TcpPlan plan, boolean advertise, boolean additional) {
        long generation = tcpGeneration;
        tcpStatus = advertise ? "Advertising listener (up to 30 seconds)"
                : plan.responder ? "Waiting for pinned TCP peer" : "Authenticating TCP peer";
        boolean accepted = submit(() -> {
            byte[] seed = null;
            ScopedTcp opened = null;
            try {
                seed = IdentityStore.load(this);
                opened = ScopedTcp.open(this, plan.network, plan.local, plan.remote, plan.port, seed, plan.peer,
                        plan.responder, advertise, () -> canKeepTcp(generation));
                if (installTcp(opened, generation, plan, additional)) opened = null;
            } catch (Exception | LinkageError failure) {
                synchronized (this) {
                    if (tcpGeneration == generation) tcpStatus = "TCP connection unsuccessful";
                }
            } finally {
                if (opened != null) {
                    try {
                        ScopedTcp.discardNative(opened.id);
                    } catch (LinkageError ignored) {
                    } finally {
                        closeSocket(opened);
                    }
                }
                if (seed != null) Arrays.fill(seed, (byte) 0);
            }
        });
        if (!accepted) tcpStatus = "TCP connection blocked";
        return accepted;
    }

    static boolean hasTcpPlan() {
        NodeService owner = active;
        if (owner == null) return false;
        synchronized (owner) {
            return owner.renewal != null;
        }
    }

    static boolean canRenewTcp() {
        NodeService owner = active;
        if (owner == null || busy()) return false;
        synchronized (owner) {
            return owner.renewal != null && visible && state() == RUNNING
                    && DevicePolicy.allowsTransfer(policyReason());
        }
    }

    static boolean renewTcp() {
        NodeService owner = active;
        return owner != null && owner.renewTcpNow();
    }

    private synchronized boolean renewTcpNow() {
        if (!canRenewTcp() || !DevicePolicy.allowsTransfer(observePolicy())) return false;
        TcpPlan plan = renewal;
        if (plan == null || !plan.scoped(this)) {
            revokeTcp();
            return false;
        }
        detachTcp();
        plan.retry.reset();
        return attemptTcp(plan, false, false);
    }

    private synchronized boolean allScoped(long generation) {
        if (!canKeepTcp(generation)) return false;
        for (ScopedTcp path : tcpPaths.values()) {
            if (!path.usable(this, () -> true)) return false;
        }
        return !tcpPaths.isEmpty();
    }

    // Only reconcile while the Java worker is idle: native snapshots can be empty in flight.
    private void reconcilePaths() {
        long[] live = new long[MAX_PATHS];
        Arrays.fill(live, -1);
        int count;
        try {
            count = NativeBridge.tcpPaths(live);
        } catch (LinkageError failure) {
            revokeTcp();
            return;
        }
        if (!PathSnapshot.valid(live, count, pathIds())) {
            revokeTcp();
            return;
        }
        Iterator<Map.Entry<Long, ScopedTcp>> iterator = tcpPaths.entrySet().iterator();
        while (iterator.hasNext()) {
            Map.Entry<Long, ScopedTcp> entry = iterator.next();
            if (!PathSnapshot.contains(live, entry.getKey())) {
                closeSocket(entry.getValue());
                iterator.remove();
            }
        }
        if (tcpPaths.isEmpty()) boundPeer = null;
    }

    private synchronized void maintainTcp(int nativeState, int reason) {
        TcpPlan plan = renewal;
        if (!visible || nativeState != RUNNING || !DevicePolicy.allowsSession(reason)
                || (!tcpPaths.isEmpty() && !allScoped(tcpGeneration))
                || (plan != null && !plan.scoped(this))) {
            if (!tcpPaths.isEmpty() || plan != null || busy()) revokeTcp();
            return;
        }
        if (busy()) return;
        boolean hadPaths = !tcpPaths.isEmpty();
        reconcilePaths();
        if (!tcpPaths.isEmpty()) {
            tcpStatus = "Authenticated TCP connected (" + tcpPaths.size() + " paths)";
            return;
        }
        if (hadPaths) tcpStatus = "Disconnected";
        plan = renewal;
        if (plan == null) return;
        if (!plan.automatic || plan.retry.exhausted()) {
            tcpStatus = plan.retry.exhausted() ? "Reconnect limit reached; use Renew TCP"
                    : "Disconnected; use Renew TCP";
            return;
        }
        if (nearbyRunning() || !DevicePolicy.allowsTransfer(reason)) return;
        long now = SystemClock.elapsedRealtime();
        plan.retry.disconnected(now);
        if (plan.retry.take(now)) {
            attemptTcp(plan, false, false);
        } else {
            tcpStatus = "Waiting to reconnect (" + plan.retry.attempts() + "/"
                    + TcpRetry.MAX_ATTEMPTS + " attempts)";
        }
    }

    static boolean submitTcp(Runnable operation) {
        NodeService owner = active;
        if (owner == null || !tcpConnected()) return false;
        long generation = owner.tcpGeneration;
        return submit(() -> {
            if (!owner.allScoped(generation)) owner.revokeTcp();
            // The native guard denies revoked operations; the caller clears its buffers.
            operation.run();
        });
    }

    static boolean command(int command) {
        if (active == null || command == CMD_START || (command == CMD_RESUME && pending.get())) return false;
        if (command == CMD_PAUSE || command == CMD_STOP) {
            active.stopNearby();
            active.revokeTcp();
        }
        try {
            return NativeBridge.serviceCommand(command) >= 0;
        } catch (LinkageError failure) {
            return false;
        }
    }

    static boolean submit(Runnable operation) {
        NodeService owner = active;
        if (owner == null || state() != RUNNING || busy()) return false;
        if (!DevicePolicy.allowsTransfer(owner.observePolicy()) || !pending.compareAndSet(false, true)) return false;
        owner.stopNearby();
        try {
            owner.worker.execute(() -> {
                try {
                    operation.run();
                } finally {
                    pending.set(false);
                }
            });
            return true;
        } catch (java.util.concurrent.RejectedExecutionException failure) {
            pending.set(false);
            return false;
        }
    }

    @Override public void onCreate() {
        super.onCreate();
        NotificationManager manager = getSystemService(NotificationManager.class);
        manager.createNotificationChannel(new NotificationChannel(
                CHANNEL, getString(R.string.app_name) + " node", NotificationManager.IMPORTANCE_LOW));
    }

    @Override public int onStartCommand(Intent intent, int flags, int startId) {
        String action = intent == null ? null : intent.getAction();
        if (STOP.equals(action) && active == this) {
            command(CMD_STOP);
            return START_NOT_STICKY;
        }
        if (!START.equals(action)) {
            stopSelf(startId);
            return START_NOT_STICKY;
        }
        if (active == this) return START_NOT_STICKY;

        try {
            Notification initial = notification("Starting");
            if (Build.VERSION.SDK_INT >= 34) {
                startForeground(NOTIFICATION, initial, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE);
            } else {
                startForeground(NOTIFICATION, initial);
            }
            if (pending.get() || NativeBridge.serviceCommand(CMD_START) != RUNNING) {
                stopForeground(STOP_FOREGROUND_REMOVE);
                stopSelf(startId);
                return START_NOT_STICKY;
            }
            active = this;
            observePolicy();
            handler.post(tick);
        } catch (RuntimeException | LinkageError failure) {
            stopSelf(startId);
        }
        return START_NOT_STICKY;
    }

    private final Runnable tick = new Runnable() {
        @Override public void run() {
            if (active != NodeService.this) return;
            int nativeState;
            try {
                nativeState = NativeBridge.serviceState();
            } catch (LinkageError failure) {
                nativeState = -7;
            }
            if ((nativeState == STOPPED || nativeState < 0) && !pending.get()) {
                stopForeground(STOP_FOREGROUND_REMOVE);
                stopSelf();
                return;
            }
            int reason = SystemClock.elapsedRealtime() - observedAt >= 2000
                    ? observePolicy() : policyReason();
            if (nearby != null) nearby.summary();
            maintainTcp(nativeState, reason);
            int current = state();
            String headline = current == RUNNING && !DevicePolicy.allowsTransfer(reason)
                    ? DevicePolicy.label(reason) : label(current);
            if (!headline.equals(shown)) {
                shown = headline;
                getSystemService(NotificationManager.class).notify(NOTIFICATION, notification(headline));
            }
            handler.postDelayed(this, 500);
        }
    };

    static String label(int state) {
        switch (state) {
            case STOPPED: return "Stopped";
            case RUNNING: return "Ready for direct transfers";
            case PAUSING: return "Pausing";
            case PAUSED: return "Paused";
            case STOPPING: return "Stopping";
            default: return "Unavailable";
        }
    }

    private Notification notification(String state) {
        PendingIntent open = PendingIntent.getActivity(this, 0,
                new Intent(this, MainActivity.class),
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        PendingIntent stop = PendingIntent.getService(this, 1,
                new Intent(this, NodeService.class).setAction(STOP),
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        return new Notification.Builder(this, CHANNEL)
                .setSmallIcon(android.R.drawable.stat_notify_sync)
                .setContentTitle(getString(R.string.app_name))
                .setContentText(state)
                .setContentIntent(open)
                .setOnlyAlertOnce(true)
                .setOngoing(true)
                .addAction(android.R.drawable.ic_menu_close_clear_cancel, "Stop", stop)
                .build();
    }

    @Override public void onDestroy() {
        handler.removeCallbacks(tick);
        stopNearby();
        revokeTcp();
        if (active == this) {
            command(CMD_STOP);
            active = null;
        }
        worker.shutdown();
        super.onDestroy();
    }

    @Override public IBinder onBind(Intent intent) {
        return null;
    }
}
