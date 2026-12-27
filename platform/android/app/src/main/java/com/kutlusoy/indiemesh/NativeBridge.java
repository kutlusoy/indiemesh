package com.kutlusoy.indiemesh;

final class NativeBridge {
    static {
        System.loadLibrary("indiemesh");
    }

    static native int peerId(byte[] seed, byte[] output);

    static final int SIMPLE_ANSWER_MAX = 16384;

    static native int simpleKey(byte[] key);
    static native int simpleOpen(byte[] dir, byte[] locale);
    static native int simpleRequest(byte[] line, byte[] output);
    static native int simpleRestore(byte[] dir, byte[] code, byte[] output);
    static native int qrDecode(byte[] luma, int width, int height, byte[] output);
    static native int simpleTick(int millis);
    static native int simpleClose();

    /** Direct links without a router: BLE connections as frame queues, Wi-Fi Aware streams as descriptors. */
    static native int bleOpen(int mtu);
    static native int blePush(int id, byte[] frame, int length);
    static native int blePull(int id, byte[] output);
    static native int bleClose(int id);
    static native int directAttach(int fd, boolean initiator);

    private NativeBridge() {}
}
