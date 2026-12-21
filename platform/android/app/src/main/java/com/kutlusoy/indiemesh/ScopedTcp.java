package com.kutlusoy.indiemesh;

import android.annotation.TargetApi;
import android.content.Context;
import android.net.ConnectivityManager;
import android.net.LinkAddress;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.os.ParcelFileDescriptor;

import java.io.IOException;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.util.function.BooleanSupplier;

@TargetApi(34)
final class ScopedTcp implements AutoCloseable {
    private static final int TIMEOUT_MS = 3000;
    private final Socket socket;
    private final Network network;
    private final InetAddress local, remote;
    private boolean closed;

    private ScopedTcp(Socket socket, Network network, InetAddress local, InetAddress remote) {
        this.socket = socket;
        this.network = network;
        this.local = local;
        this.remote = remote;
    }

    boolean usable(Context context, BooleanSupplier permitted) {
        try {
            requireScope(context, network, local, remote, permitted);
            return true;
        } catch (IOException | RuntimeException failure) {
            return false;
        }
    }

    private static void requireScope(Context context, Network network, InetAddress local,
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
    // The owner must close its previous session before opening another.
    static ScopedTcp open(Context context, Network network, InetAddress local, InetAddress remote,
                          int port, byte[] seed, byte[] peer, boolean responder,
                          BooleanSupplier permitted) throws IOException {
        if (port < 1 || port > 65535 || seed == null || seed.length != 32
                || !NearbyDiscovery.validPinned(peer) || local == null || remote == null) {
            throw new IOException("Invalid TCP parameters");
        }
        requireScope(context, network, local, remote, permitted);
        Socket socket = null;
        boolean handedOff = false;
        boolean nativeOpened = false;
        try {
            if (responder) {
                try (ServerSocket listener = new ServerSocket()) {
                    listener.bind(new InetSocketAddress(local, port), 1);
                    listener.setSoTimeout(TIMEOUT_MS);
                    socket = listener.accept();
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
                int result = NativeBridge.tcpOpen(descriptor.getFd(), seed, peer, responder);
                if (result != 0) throw new IOException("TCP authentication failed: " + result);
                nativeOpened = true;
            }
            requireScope(context, network, local, remote, permitted);
            ScopedTcp session = new ScopedTcp(socket, network, local, remote);
            handedOff = true;
            return session;
        } finally {
            if (!handedOff) {
                try {
                    if (nativeOpened) NativeBridge.tcpClose();
                } finally {
                    if (socket != null) socket.close();
                }
            }
        }
    }

    @Override public synchronized void close() throws IOException {
        if (closed) return;
        closed = true;
        try {
            NativeBridge.tcpClose();
        } finally {
            socket.close();
        }
    }
}
