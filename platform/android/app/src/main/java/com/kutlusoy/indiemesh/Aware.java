package com.kutlusoy.indiemesh;

import android.annotation.SuppressLint;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.net.ConnectivityManager;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.NetworkRequest;
import android.net.wifi.aware.AttachCallback;
import android.net.wifi.aware.DiscoverySessionCallback;
import android.net.wifi.aware.PeerHandle;
import android.net.wifi.aware.PublishConfig;
import android.net.wifi.aware.PublishDiscoverySession;
import android.net.wifi.aware.SubscribeConfig;
import android.net.wifi.aware.SubscribeDiscoverySession;
import android.net.wifi.aware.WifiAwareManager;
import android.net.wifi.aware.WifiAwareNetworkInfo;
import android.net.wifi.aware.WifiAwareNetworkSpecifier;
import android.net.wifi.aware.WifiAwareSession;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.ParcelFileDescriptor;

import java.net.Inet6Address;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.NetworkInterface;
import java.net.ServerSocket;
import java.net.Socket;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/**
 * Wi-Fi Aware as a carrier of IndieMesh links (IM-Radio: direct links without a router), from
 * Android 10. Both devices publish and subscribe under one service name; discovery is a hint
 * only. The publisher opens a data path to the subscriber over an open network request,
 * listens on the link-local address of that path and tells the subscriber the port by discovery
 * message; the subscriber connects through the path's own network. The stream is handed to the
 * node as a descriptor; the node's handshake decides who the peer is. Nothing here is global:
 * sockets are bound to the path's network and everything of one path ends with that path.
 */
@SuppressLint("MissingPermission")
final class Aware {
    static final String SERVICE = "indiemesh-v1";
    private static final int MAX_PATHS = 4;
    private static final long RETRY_MS = 30_000;
    private static final long PATH_MS = 20_000;
    private static final int MSG_HELLO = 1;
    private static final int MSG_PORT = 2;

    private final Context context;
    private final HandlerThread thread = new HandlerThread("indiemesh-aware");
    private final Handler handler;
    private final Map<Object, Path> paths = new HashMap<>();
    private final Map<Object, Long> tried = new HashMap<>();
    private WifiAwareSession session;
    private PublishDiscoverySession publish;
    private SubscribeDiscoverySession subscribe;
    private boolean running;
    private String status = "";
    private BroadcastReceiver state;

    /** One data path to one peer: the network request, its socket and what ends with it. */
    private final class Path {
        final PeerHandle peer;
        final boolean server;
        ConnectivityManager.NetworkCallback callback;
        ServerSocket listener;
        Network network;
        Inet6Address address;
        int port;
        boolean done;
        final Runnable timeout = () -> end(this);

        Path(PeerHandle peer, boolean server) {
            this.peer = peer;
            this.server = server;
        }
    }

    Aware(Context context) {
        this.context = context.getApplicationContext();
        thread.start();
        handler = new Handler(thread.getLooper());
    }

    synchronized String status() {
        return status;
    }

    synchronized boolean running() {
        return running;
    }

    static boolean supported(Context context) {
        return Build.VERSION.SDK_INT >= 29
                && context.getPackageManager().hasSystemFeature("android.hardware.wifi.aware");
    }

    synchronized void start() {
        if (running) return;
        if (!supported(context)) {
            status = "unsupported";
            return;
        }
        if (!Nearby.hasAwarePermissions(context)) {
            status = "permission";
            return;
        }
        WifiAwareManager manager = (WifiAwareManager) context.getSystemService(Context.WIFI_AWARE_SERVICE);
        if (manager == null || !manager.isAvailable()) {
            status = "off";
            watch(manager);
            return;
        }
        running = true;
        status = "";
        watch(manager);
        try {
            manager.attach(new AttachCallback() {
                @Override public void onAttached(WifiAwareSession attached) {
                    synchronized (Aware.this) {
                        if (!running) {
                            attached.close();
                            return;
                        }
                        session = attached;
                        discover();
                    }
                }

                @Override public void onAttachFailed() {
                    synchronized (Aware.this) {
                        status = "failed";
                        running = false;
                    }
                }
            }, handler);
        } catch (RuntimeException e) {
            running = false;
            status = "failed";
        }
    }

    /** Wi-Fi Aware comes and goes with the Wi-Fi state; the node asks again from its supervision. */
    private void watch(WifiAwareManager manager) {
        if (state != null) return;
        state = new BroadcastReceiver() {
            @Override public void onReceive(Context c, Intent intent) {
                synchronized (Aware.this) {
                    boolean available = manager != null && manager.isAvailable();
                    if (!available && running) {
                        stopNow();
                        status = "off";
                    } else if (available && !running && status.equals("off")) {
                        status = "";
                        start();
                    }
                }
            }
        };
        context.registerReceiver(state, new IntentFilter(WifiAwareManager.ACTION_WIFI_AWARE_STATE_CHANGED));
    }

    synchronized void stop() {
        if (state != null) {
            try {
                context.unregisterReceiver(state);
            } catch (RuntimeException ignored) {
                // Not registered any more.
            }
            state = null;
        }
        stopNow();
        status = "";
    }

    private void stopNow() {
        running = false;
        for (Path path : new ArrayList<>(paths.values())) end(path);
        if (publish != null) publish.close();
        if (subscribe != null) subscribe.close();
        if (session != null) session.close();
        publish = null;
        subscribe = null;
        session = null;
    }

    private void discover() {
        session.publish(new PublishConfig.Builder().setServiceName(SERVICE).build(),
                new DiscoverySessionCallback() {
                    @Override public void onPublishStarted(PublishDiscoverySession started) {
                        synchronized (Aware.this) {
                            publish = started;
                        }
                    }

                    @Override public void onMessageReceived(PeerHandle peer, byte[] message) {
                        synchronized (Aware.this) {
                            if (message.length == 1 && message[0] == MSG_HELLO) serve(peer);
                        }
                    }
                }, handler);
        session.subscribe(new SubscribeConfig.Builder().setServiceName(SERVICE).build(),
                new DiscoverySessionCallback() {
                    @Override public void onSubscribeStarted(SubscribeDiscoverySession started) {
                        synchronized (Aware.this) {
                            subscribe = started;
                        }
                    }

                    @Override public void onServiceDiscovered(PeerHandle peer, byte[] info, List<byte[]> filter) {
                        synchronized (Aware.this) {
                            dial(peer);
                        }
                    }

                    @Override public void onMessageReceived(PeerHandle peer, byte[] message) {
                        synchronized (Aware.this) {
                            Path path = paths.get(peer);
                            if (path != null && !path.server && message.length == 3 && message[0] == MSG_PORT) {
                                path.port = ((message[1] & 0xff) << 8) | (message[2] & 0xff);
                                connect(path);
                            }
                        }
                    }
                }, handler);
    }

    /** The subscriber side: ask for a data path to the publisher and tell it so. */
    private void dial(PeerHandle peer) {
        long now = System.currentTimeMillis();
        Long last = tried.get(peer);
        if (!running || subscribe == null || paths.containsKey(peer) || paths.size() >= MAX_PATHS
                || (last != null && now - last < RETRY_MS)) return;
        if (tried.size() > 64) tried.clear();
        tried.put(peer, now);
        Path path = new Path(peer, false);
        paths.put(peer, path);
        request(path, subscribe);
        subscribe.sendMessage(peer, 0, new byte[]{MSG_HELLO});
        handler.postDelayed(path.timeout, PATH_MS);
    }

    /** The publisher side: the subscriber asked; ask for the same path and listen on it. */
    private void serve(PeerHandle peer) {
        if (!running || publish == null || paths.containsKey(peer) || paths.size() >= MAX_PATHS) return;
        Path path = new Path(peer, true);
        paths.put(peer, path);
        request(path, publish);
        handler.postDelayed(path.timeout, PATH_MS);
    }

    private void request(Path path, android.net.wifi.aware.DiscoverySession discovery) {
        ConnectivityManager manager = context.getSystemService(ConnectivityManager.class);
        WifiAwareNetworkSpecifier spec = new WifiAwareNetworkSpecifier.Builder(discovery, path.peer).build();
        NetworkRequest request = new NetworkRequest.Builder()
                .addTransportType(NetworkCapabilities.TRANSPORT_WIFI_AWARE)
                .setNetworkSpecifier(spec).build();
        path.callback = new ConnectivityManager.NetworkCallback() {
            @Override public void onCapabilitiesChanged(Network network, NetworkCapabilities caps) {
                synchronized (Aware.this) {
                    if (path.done || path.network != null) return;
                    if (!(caps.getTransportInfo() instanceof WifiAwareNetworkInfo)) return;
                    WifiAwareNetworkInfo info = (WifiAwareNetworkInfo) caps.getTransportInfo();
                    path.network = network;
                    path.address = info.getPeerIpv6Addr();
                    if (path.server) listen(path, network);
                    else if (path.port != 0) connect(path);
                }
            }

            @Override public void onLost(Network network) {
                synchronized (Aware.this) {
                    end(path);
                }
            }

            @Override public void onUnavailable() {
                synchronized (Aware.this) {
                    end(path);
                }
            }
        };
        manager.requestNetwork(request, path.callback, handler);
    }

    /** Listens on the link-local address of this path only, never globally, and sends the port. */
    private void listen(Path path, Network network) {
        try {
            ConnectivityManager manager = context.getSystemService(ConnectivityManager.class);
            LinkProperties props = manager.getLinkProperties(network);
            InetAddress local = null;
            if (props != null) {
                for (android.net.LinkAddress link : props.getLinkAddresses()) {
                    if (link.getAddress() instanceof Inet6Address && link.getAddress().isLinkLocalAddress()) {
                        local = link.getAddress();
                    }
                }
            }
            if (local == null) {
                end(path);
                return;
            }
            ServerSocket listener = new ServerSocket();
            listener.bind(new InetSocketAddress(local, 0));
            path.listener = listener;
            publish.sendMessage(path.peer, 0, new byte[]{MSG_PORT,
                    (byte) (listener.getLocalPort() >> 8), (byte) listener.getLocalPort()});
            Thread accept = new Thread(() -> {
                try {
                    hand(listener.accept(), false, path);
                } catch (java.io.IOException e) {
                    synchronized (Aware.this) {
                        end(path);
                    }
                }
            }, "indiemesh-aware-accept");
            accept.setDaemon(true);
            accept.start();
        } catch (java.io.IOException | RuntimeException e) {
            end(path);
        }
    }

    /** The client side: a socket made by the path's own network, to the scoped address. */
    private void connect(Path path) {
        if (path.network == null || path.address == null || path.port == 0 || path.done) return;
        Network network = path.network;
        Inet6Address address = scoped(path, network);
        int port = path.port;
        Thread connect = new Thread(() -> {
            try {
                Socket socket = network.getSocketFactory().createSocket();
                socket.connect(new InetSocketAddress(address, port), 5000);
                hand(socket, true, path);
            } catch (java.io.IOException | RuntimeException e) {
                synchronized (Aware.this) {
                    end(path);
                }
            }
        }, "indiemesh-aware-connect");
        connect.setDaemon(true);
        connect.start();
    }

    /** The peer address with the interface of the path as its scope. */
    private Inet6Address scoped(Path path, Network network) {
        try {
            if (path.address.getScopeId() != 0 || path.address.getScopedInterface() != null) return path.address;
            LinkProperties props = context.getSystemService(ConnectivityManager.class).getLinkProperties(network);
            NetworkInterface iface = props == null ? null : NetworkInterface.getByName(props.getInterfaceName());
            if (iface != null) return Inet6Address.getByAddress(null, path.address.getAddress(), iface);
        } catch (java.io.IOException | RuntimeException ignored) {
            // The address as it is may still work.
        }
        return path.address;
    }

    /** Gives the stream to the node: a duplicate descriptor the node owns, the socket closed here. */
    private void hand(Socket socket, boolean initiator, Path path) {
        int result = -1;
        try {
            ParcelFileDescriptor duplicate = ParcelFileDescriptor.fromSocket(socket);
            int fd = duplicate.detachFd();
            socket.close();
            result = NativeBridge.directAttach(fd, initiator);
        } catch (java.io.IOException | RuntimeException ignored) {
            // The path ends below.
        }
        // A path that carries no session is released; one that does lives until the network is lost.
        if (result != 0) {
            synchronized (this) {
                end(path);
            }
        } else {
            handler.removeCallbacks(path.timeout);
        }
    }

    /** Ends one path: its callback, its listener and its entry; nothing else is touched. */
    private void end(Path path) {
        if (path.done) return;
        path.done = true;
        handler.removeCallbacks(path.timeout);
        paths.remove(path.peer);
        try {
            if (path.callback != null) context.getSystemService(ConnectivityManager.class).unregisterNetworkCallback(path.callback);
            if (path.listener != null) path.listener.close();
        } catch (java.io.IOException | RuntimeException ignored) {
            // Already released.
        }
    }
}
