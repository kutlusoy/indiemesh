package org.indiemesh.reference;

final class NativeBridge {
    static {
        System.loadLibrary("indiemesh");
    }

    static native int peerId(byte[] seed, byte[] output);

    static native int exchange(
            byte[] seed, byte[] peer, byte[] localAddress, int localPort,
            byte[] remoteAddress, int remotePort, boolean receive,
            byte[] message, byte[] output);

    private NativeBridge() {}
}
