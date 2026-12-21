package com.kutlusoy.indiemesh;

import android.annotation.TargetApi;
import android.content.Context;
import android.net.Network;
import android.net.nsd.NsdManager;
import android.net.nsd.NsdServiceInfo;

import java.io.IOException;
import java.security.SecureRandom;

@TargetApi(34)
final class NearbyAdvertisement implements NsdManager.RegistrationListener, AutoCloseable {
    private final NsdManager nsd;
    private boolean closed;
    private boolean registered;
    private boolean failed;
    private boolean retriedUnregister;

    private NearbyAdvertisement(NsdManager nsd) {
        this.nsd = nsd;
    }

    static NsdServiceInfo info(Network network, int port, byte[] identity, byte[] alias) {
        if (network == null || port < 1 || port > 65535
                || !NearbyDiscovery.validPinned(identity) || alias == null || alias.length != 16) {
            throw new IllegalArgumentException("Invalid advertisement");
        }
        NsdServiceInfo info = new NsdServiceInfo();
        info.setServiceType(NearbyDiscovery.TYPE + ".");
        info.setServiceName("im-" + NearbyDiscovery.encodeHex(alias));
        info.setNetwork(network);
        info.setPort(port);
        info.setAttribute("v", "1");
        info.setAttribute("id", NearbyDiscovery.encodeHex(identity));
        return info;
    }

    static NearbyAdvertisement start(Context context, Network network, int port, byte[] identity)
            throws IOException {
        NsdManager manager = context.getSystemService(NsdManager.class);
        if (manager == null) throw new IOException("NSD unavailable");
        byte[] alias = new byte[16];
        new SecureRandom().nextBytes(alias);
        NearbyAdvertisement publication = new NearbyAdvertisement(manager);
        try {
            manager.registerService(info(network, port, identity, alias), NsdManager.PROTOCOL_DNS_SD,
                    context.getMainExecutor(), publication);
            return publication;
        } catch (RuntimeException failure) {
            publication.close();
            throw new IOException("NSD registration unavailable", failure);
        }
    }

    synchronized boolean ready() {
        return registered && !closed && !failed;
    }

    synchronized boolean failed() {
        return failed || closed;
    }

    @Override public synchronized void onServiceRegistered(NsdServiceInfo info) {
        if (closed) unregister();
        else registered = true;
    }

    @Override public synchronized void onRegistrationFailed(NsdServiceInfo info, int error) {
        failed = true;
        registered = false;
    }

    @Override public synchronized void onServiceUnregistered(NsdServiceInfo info) {
        registered = false;
        closed = true;
    }

    @Override public synchronized void onUnregistrationFailed(NsdServiceInfo info, int error) {
        failed = true;
        registered = false;
        if (closed && !retriedUnregister) {
            retriedUnregister = true;
            unregister();
        }
    }

    private void unregister() {
        try {
            nsd.unregisterService(this);
        } catch (RuntimeException ignored) {
            // A late successful registration callback will try again.
        }
    }

    @Override public synchronized void close() {
        if (closed) return;
        closed = true;
        registered = false;
        unregister();
    }
}
