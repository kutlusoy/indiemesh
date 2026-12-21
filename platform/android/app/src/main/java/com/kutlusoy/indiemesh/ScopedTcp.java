package com.kutlusoy.indiemesh;

import android.annotation.TargetApi;
import android.content.Context;
import android.net.ConnectivityManager;
import android.net.LinkAddress;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.os.ParcelFileDescriptor;
import android.os.SystemClock;

import java.io.IOException;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.net.SocketTimeoutException;
import java.util.function.BooleanSupplier;

@TargetApi(34)
final class ScopedTcp implements AutoCloseable {
    private static final int TIMEOUT_MS = 3000;
    private static final int ADVERTISE_MS = 30000;
    private static final int ACCEPT_POLL_MS = 250;
    private final Socket socket;
    final long id;
    private final Network network;
    private final InetAddress local, remote;
    private boolean closed;

    private ScopedTcp(Socket socket, Network network, InetAddress local, InetAddress remote, long id) {
        this.socket = socket;
        this.id = id;
        this.network = network;
        this.local = local;
        this.remote = remote;
    }

    String description() {
        return "Path " + id + ": " + local.getHostAddress() + ":" + socket.getLocalPort()
                + " / " + remote.getHostAddress() + ":" + socket.getPort();
    }

    boolean usable(Context context, BooleanSupplier permitted) {
        try {
            requireScope(context, network, local, remote, permitted);
            return true;
        } catch (IOException | RuntimeException failure) {
            return false;
        }
    }

    static void requireScope(Context context, Network network, InetAddress local,
                                     InetAddress remote, BooleanSupplier permitted) throws IOException {
        ConnectivityManager connectivity = context.getSystemService(ConnectivityManager.class);
        if (!permitted.getAsBoolean() || connectivity == null || network == null
                || !network.equals(connectivity.getActiveNetwork())) {
            throw new IOException("Network or policy unavailable");
        }
        NetworkCapabilities caps = connectivity.getNetworkCapabilities(network);
        if (caps == null || caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)
                || caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)
                || !(caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)
                    || caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET))
                || !caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
                || !caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_ROAMING)) {
            throw new IOException("Network not permitted");
        }
        LinkProperties links = connectivity.getLinkProperties(network);
        if (links != null) {
            for (LinkAddress address : links.getLinkAddresses()) {
                if (local.equals(address.getAddress())
                        && NearbyDiscovery.onSubnet(remote, local, address.getPrefixLength())) return;
            }
        }
        throw new IOException("Endpoint not on the selected local prefix");
    }

    // Invoke on a supervised worker, never on the main thread.
    // The owner must reconcile each returned path with the native pool.
    static ScopedTcp open(Context context, Network network, InetAddress local, InetAddress remote,
                          int port, byte[] seed, byte[] peer, boolean responder, boolean advertise,
                          BooleanSupplier permitted) throws IOException {
        if (port < 1 || port > 65535 || seed == null || seed.length != 32
                || !NearbyDiscovery.validPinned(peer) || local == null || remote == null
                || (advertise && !responder)) {
            throw new IOException("Invalid TCP parameters");
        }
        requireScope(context, network, local, remote, permitted);
        Socket socket = null;
        boolean handedOff = false;
        long pathId = -1;
        try {
            if (responder) {
                try (ServerSocket listener = new ServerSocket()) {
                    listener.bind(new InetSocketAddress(local, port), 1);
                    if (advertise) {
                        byte[] identity = new byte[38];
                        if (NativeBridge.peerId(seed, identity) != 0) {
                            throw new IOException("Local identity unavailable");
                        }
                        requireScope(context, network, local, remote, permitted);
                        try (NearbyAdvertisement publication = NearbyAdvertisement.start(
                                context, network, listener.getLocalPort(), identity)) {
                            socket = acceptAdvertised(listener, publication, context, network,
                                    local, remote, permitted);
                        }
                    } else {
                        listener.setSoTimeout(TIMEOUT_MS);
                        socket = listener.accept();
                    }
                }
            } else {
                socket = network.getSocketFactory().createSocket();
                socket.bind(new InetSocketAddress(local, 0));
                socket.connect(new InetSocketAddress(remote, port), TIMEOUT_MS);
            }
            requireScope(context, network, local, remote, permitted);
            if (!local.equals(socket.getLocalAddress()) || !remote.equals(socket.getInetAddress())
                    || (responder ? socket.getLocalPort() != port : socket.getPort() != port)) {
                throw new IOException("Connected endpoint mismatch");
            }
            try (ParcelFileDescriptor descriptor = ParcelFileDescriptor.fromSocket(socket)) {
                pathId = NativeBridge.tcpAttach(descriptor.getFd(), seed, peer, responder);
                if (pathId < 0) throw new IOException("TCP authentication failed: " + pathId);
            }
            requireScope(context, network, local, remote, permitted);
            ScopedTcp session = new ScopedTcp(socket, network, local, remote, pathId);
            handedOff = true;
            return session;
        } finally {
            if (!handedOff) {
                try {
                    if (pathId >= 0) discardNative(pathId);
                } finally {
                    if (socket != null) socket.close();
                }
            }
        }
    }

    private static Socket acceptAdvertised(ServerSocket listener, NearbyAdvertisement publication,
                                           Context context, Network network, InetAddress local,
                                           InetAddress remote, BooleanSupplier permitted) throws IOException {
        long deadline = SystemClock.elapsedRealtime() + ADVERTISE_MS;
        listener.setSoTimeout(ACCEPT_POLL_MS);
        while (SystemClock.elapsedRealtime() < deadline) {
            requireScope(context, network, local, remote, permitted);
            if (publication.failed()) throw new IOException("Advertisement failed");
            if (!publication.ready()) {
                SystemClock.sleep(ACCEPT_POLL_MS);
                continue;
            }
            try {
                Socket accepted = listener.accept();
                if (SystemClock.elapsedRealtime() >= deadline || publication.failed()
                        || !permitted.getAsBoolean()) {
                    accepted.close();
                    throw new IOException("Listener no longer permitted");
                }
                return accepted;
            } catch (SocketTimeoutException ignored) {
                // Recheck local policy before the next bounded accept.
            }
        }
        throw new SocketTimeoutException("Advertisement window expired");
    }

    static void discardNative(long pathId) {
        int result = NativeBridge.tcpClosePath(pathId);
        if (result != 0 && result != -10) NativeBridge.tcpClose();
    }

    // Java owns this socket, Rust owns a duplicate. The owner retires the native path first.
    @Override public synchronized void close() throws IOException {
        if (closed) return;
        closed = true;
        socket.close();
    }
}
