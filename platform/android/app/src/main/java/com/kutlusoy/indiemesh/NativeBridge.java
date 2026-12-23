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

    private NativeBridge() {}
}
