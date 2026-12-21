package com.kutlusoy.indiemesh;

import android.annotation.TargetApi;
import android.content.Context;
import android.net.ConnectivityManager;
import android.net.LinkAddress;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.nsd.NsdManager;
import android.net.nsd.NsdServiceInfo;
import android.os.SystemClock;

import java.net.Inet4Address;
import java.net.InetAddress;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.Map;
import java.util.function.BooleanSupplier;

@TargetApi(34)
final class NearbyDiscovery implements NsdManager.DiscoveryListener {
    static final String TYPE = "_indiemesh._tcp";
    private static final int MAX_WATCHES = 4;
    private static final int MAX_ADDRESSES = 4;
    private static final long WINDOW_MS = 30_000;

    private final Context context;
    private final NsdManager nsd;
    private final ConnectivityManager connectivity;
    private final Network network;
    private final byte[] peer;
    private final BooleanSupplier allowed;
    private final long deadline = SystemClock.elapsedRealtime() + WINDOW_MS;
    private final Map<String, Watch> watches = new LinkedHashMap<>();
    private int attempts;
    private boolean closed;
    private String status = "Looking for the pinned peer";

    NearbyDiscovery(Context context, byte[] peer, BooleanSupplier allowed) {
        this.context = context;
        this.peer = peer.clone();
        this.allowed = allowed;
        nsd = context.getSystemService(NsdManager.class);
        connectivity = context.getSystemService(ConnectivityManager.class);
        network = connectivity == null ? null : connectivity.getActiveNetwork();
    }

    boolean start() {
        if (nsd == null || !usable()) return false;
        try {
            nsd.discoverServices(TYPE, NsdManager.PROTOCOL_DNS_SD, network,
                    context.getMainExecutor(), this);
            return true;
        } catch (RuntimeException failure) {
            finish("Discovery unavailable");
            return false;
        }
    }

    private boolean usable() {
        if (closed || network == null || !allowed.getAsBoolean()
                || SystemClock.elapsedRealtime() >= deadline) return false;
        try {
            if (!network.equals(connectivity.getActiveNetwork())) return false;
            NetworkCapabilities caps = connectivity.getNetworkCapabilities(network);
            return caps != null
                    && (caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)
                        || caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET))
                    && !caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)
                    && !caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)
                    && caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
                    && caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_ROAMING);
        } catch (RuntimeException failure) {
            return false;
        }
    }

    private boolean check() {
        if (usable()) return true;
        finish("Discovery stopped");
        return false;
    }

    boolean running() {
        return !closed;
    }

    static final class Candidate {
        final Network network;
        final InetAddress local, remote;
        final int port;
        final byte[] peer;

        Candidate(Network network, InetAddress local, InetAddress remote, int port, byte[] peer) {
            this.network = network;
            this.local = local;
            this.remote = remote;
            this.port = port;
            this.peer = peer.clone();
        }

        String endpoint() { return remote.getHostAddress() + ":" + port; }
    }

    Candidate firstCandidate(byte[] expected) {
        if (!check() || !Arrays.equals(peer, expected)) return null;
        for (Watch watch : watches.values()) {
            if (!watch.candidates.isEmpty()) return watch.candidates.values().iterator().next();
        }
        return null;
    }

    String summary() {
        if (!check()) return status;
        LinkedHashSet<String> addresses = new LinkedHashSet<>();
        for (Watch watch : watches.values()) addresses.addAll(watch.candidates.keySet());
        if (addresses.isEmpty()) return status;
        return "Unverified TCP hints (" + addresses.size() + "):\n"
                + String.join("\n", addresses);
    }

    void finish(String reason) {
        if (closed) return;
        closed = true;
        status = reason;
        for (Watch watch : watches.values()) watch.stop();
        watches.clear();
        stopBrowse();
    }

    private void stopBrowse() {
        if (nsd == null) return;
        try {
            nsd.stopServiceDiscovery(this);
        } catch (RuntimeException ignored) {
            // A late start callback will attempt to stop again.
        }
    }

    private boolean scoped(NsdServiceInfo info) {
        String type = info.getServiceType();
        return network.equals(info.getNetwork())
                && (TYPE.equalsIgnoreCase(type) || (TYPE + ".").equalsIgnoreCase(type)
                    || (TYPE + ".local.").equalsIgnoreCase(type));
    }

    @Override public void onDiscoveryStarted(String serviceType) {
        if (closed) stopBrowse();
        else check();
    }

    @Override public void onStartDiscoveryFailed(String serviceType, int errorCode) {
        finish("Discovery unavailable");
    }

    @Override public void onStopDiscoveryFailed(String serviceType, int errorCode) {
        // Never process callbacks after the local stop.
        closed = true;
    }

    @Override public void onDiscoveryStopped(String serviceType) {
        finish("Discovery stopped");
    }

    @Override public void onServiceFound(NsdServiceInfo info) {
        if (!check() || !scoped(info) || attempts >= MAX_WATCHES) return;
        String name = info.getServiceName();
        if (name == null || name.isEmpty() || name.length() > 255 || watches.containsKey(name)) return;
        Watch watch = new Watch(name);
        watches.put(name, watch);
        attempts++;
        try {
            nsd.registerServiceInfoCallback(info, context.getMainExecutor(), watch);
        } catch (RuntimeException failure) {
            watches.remove(name);
        }
    }

    @Override public void onServiceLost(NsdServiceInfo info) {
        if (!check() || !scoped(info)) return;
        Watch watch = watches.remove(info.getServiceName());
        if (watch != null) watch.stop();
    }

    static boolean validPinned(byte[] peer) {
        return peer != null && peer.length == 38 && peer[0] == 0 && peer[1] == 0x24
                && peer[2] == 8 && peer[3] == 1 && peer[4] == 0x12 && peer[5] == 0x20;
    }

    static boolean matchesPinned(Map<String, byte[]> attributes, byte[] expected) {
        if (!validPinned(expected) || !Arrays.equals(attributes.get("v"), new byte[]{'1'})) {
            return false;
        }
        byte[] advertised = attributes.get("id");
        return Arrays.equals(advertised, expected)
                || Arrays.equals(advertised, encodeHex(expected).getBytes(java.nio.charset.StandardCharsets.US_ASCII));
    }

    static String encodeHex(byte[] bytes) {
        char[] result = new char[bytes.length * 2];
        String digits = "0123456789abcdef";
        for (int i = 0; i < bytes.length; i++) {
            result[2 * i] = digits.charAt((bytes[i] & 255) >>> 4);
            result[2 * i + 1] = digits.charAt(bytes[i] & 15);
        }
        return new String(result);
    }

    private static long ipv4(InetAddress address) {
        long value = 0;
        for (byte octet : address.getAddress()) value = (value << 8) | (octet & 255);
        return value;
    }

    static boolean onSubnet(InetAddress remote, InetAddress local, int prefix) {
        if (!(remote instanceof Inet4Address) || !(local instanceof Inet4Address)
                || remote.isAnyLocalAddress() || remote.isLoopbackAddress()
                || remote.isMulticastAddress() || local.isLoopbackAddress()
                || remote.equals(local)) return false;
        if (prefix < 1 || prefix > 31) return false;
        long value = ipv4(remote);
        long first = value >>> 24;
        if (first == 0 || first >= 224) return false;
        long mask = (0xffffffffL << (32 - prefix)) & 0xffffffffL;
        long base = ipv4(local) & mask;
        return (value & mask) == base
                && (prefix == 31 || (value != base && value != (base | (0xffffffffL ^ mask))));
    }

    private final class Watch implements NsdManager.ServiceInfoCallback {
        private final String name;
        private final Map<String, Candidate> candidates = new LinkedHashMap<>();
        private boolean stopped;

        Watch(String name) {
            this.name = name;
        }

        void stop() {
            if (stopped) return;
            stopped = true;
            candidates.clear();
            try {
                nsd.unregisterServiceInfoCallback(this);
            } catch (RuntimeException ignored) {
                // Invalidated callbacks cannot publish candidates.
            }
        }

        @Override public void onServiceInfoCallbackRegistrationFailed(int errorCode) {
            if (watches.get(name) == this) watches.remove(name);
            stopped = true;
            candidates.clear();
        }

        @Override public void onServiceInfoCallbackUnregistered() {
            stopped = true;
            candidates.clear();
            if (watches.get(name) == this) watches.remove(name);
        }

        @Override public void onServiceLost() {
            candidates.clear();
        }

        @Override public void onServiceUpdated(NsdServiceInfo info) {
            candidates.clear();
            if (stopped || watches.get(name) != this || !check() || !scoped(info)
                    || !matchesPinned(info.getAttributes(), peer)
                    || info.getPort() < 1 || info.getPort() > 65535) return;
            try {
                LinkProperties links = connectivity.getLinkProperties(network);
                if (links == null) return;
                int inspected = 0;
                for (InetAddress address : info.getHostAddresses()) {
                    if (++inspected > 16 || candidates.size() >= MAX_ADDRESSES) break;
                    for (LinkAddress local : links.getLinkAddresses()) {
                        if (onSubnet(address, local.getAddress(), local.getPrefixLength())) {
                            Candidate candidate = new Candidate(network, local.getAddress(), address,
                                                    info.getPort(), peer);
                            candidates.put(candidate.endpoint(), candidate);
                            break;
                        }
                    }
                }
            } catch (RuntimeException failure) {
                candidates.clear();
            }
        }
    }
}
