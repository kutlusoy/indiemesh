package com.kutlusoy.indiemesh;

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

    static native int tcpOpen(int fd, byte[] seed, byte[] peer, boolean responder);
    static native int tcpConnected();
    static native int tcpClose();
    static native int tcpSend(byte[] data);
    static native int tcpReceive(byte[] output);

    static native long tcpAttach(int fd, byte[] seed, byte[] peer, boolean responder);
    static native int tcpPaths(long[] paths);
    static native int tcpQuality(long[] output);
    static native int tcpClosePath(long id);
    static native int tcpSendOn(long id, byte[] data);
    static native long tcpSendNext(byte[] data);
    static native long tcpSendPreferred(byte[] data);
    static native int tcpReceiveOn(long id, byte[] output);

    static final int SIMPLE_ANSWER_MAX = 16384;

    static native int simpleOpen(byte[] dir, byte[] locale);
    static native int simpleRequest(byte[] line, byte[] output);
    static native int simpleRestore(byte[] dir, byte[] code, byte[] output);
    static native int simpleTick(int millis);
    static native int simpleClose();

    private NativeBridge() {}
}
