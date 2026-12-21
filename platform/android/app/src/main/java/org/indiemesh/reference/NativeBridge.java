package org.indiemesh.reference;

final class NativeBridge {
    static {
        System.loadLibrary("indiemesh");
    }

    static native int serviceState();
    static native int serviceCommand(int command);
    static native int serviceObserve(int battery, int thermal, int transport, int flags);
    static native int servicePolicyReason();

    static native int peerId(byte[] seed, byte[] output);

    static native int exchange(
            byte[] seed, byte[] peer, byte[] localAddress, int localPort,
            byte[] remoteAddress, int remotePort, boolean receive,
            byte[] message, byte[] output);

    private NativeBridge() {}
}
