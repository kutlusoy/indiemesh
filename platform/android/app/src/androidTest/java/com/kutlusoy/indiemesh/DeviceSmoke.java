package com.kutlusoy.indiemesh;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.Context;
import android.content.SharedPreferences;
import android.os.Bundle;
import java.util.Arrays;

public final class DeviceSmoke extends Instrumentation {
    private String stage;

    @Override public void onCreate(Bundle arguments) {
        super.onCreate(arguments);
        stage = arguments == null ? null : arguments.getString("stage");
        start();
    }

    @Override public void onStart() {
        Bundle result = new Bundle();
        try {
            verify();
            result.putString("smoke", "passed");
            finish(Activity.RESULT_OK, result);
        } catch (Exception | AssertionError | LinkageError failure) {
            result.putString("smoke", "failed");
            result.putString("reason", failure.getClass().getSimpleName() + ": " + failure.getMessage());
            finish(Activity.RESULT_CANCELED, result);
        }
    }

    private static void require(boolean condition, String reason) {
        if (!condition) throw new AssertionError(reason);
    }

    private static byte[] hex(String value) {
        byte[] bytes = new byte[value.length() / 2];
        for (int i = 0; i < bytes.length; i++) {
            bytes[i] = (byte) Integer.parseInt(value.substring(2 * i, 2 * i + 2), 16);
        }
        return bytes;
    }

    private void verify() throws Exception {
        Context target = getTargetContext();
        require("com.kutlusoy.indiemesh.debug".equals(target.getPackageName()), "target package");
        require("IndieMesh (Debug)".contentEquals(target.getApplicationInfo()
                .loadLabel(target.getPackageManager())), "label");
        byte[] vector = hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60");
        byte[] expected = hex("002408011220d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");
        byte[] id = new byte[38];
        require(NativeBridge.peerId(vector, id) == 0 && Arrays.equals(expected, id), "JNI identity vector");
        require(NativeBridge.peerId(new byte[31], id) == -1, "invalid seed");
        require(NativeBridge.serviceState() == 0, "initial stopped");
        byte[] address = {127, 0, 0, 1};
        byte[] output = new byte[4096];
        try {
            require(NativeBridge.serviceCommand(0) == 1, "start");
            require(NativeBridge.servicePolicyReason() == 1, "missing observation");
            Arrays.fill(output, (byte) 0xff);
            require(NativeBridge.exchange(vector, expected, address, 32001, address, 32002,
                    false, new byte[]{42}, output) == -9, "unobserved operation denied");
            for (byte value : output) require(value == 0, "output cleared");
            require(NativeBridge.serviceObserve(80, 0, 1, 2) == 0, "healthy observation");
            require(NativeBridge.exchange(vector, expected, address, 32001, address, 32002,
                    false, new byte[]{42}, output) == -1, "self peer rejected");
            require(NativeBridge.serviceCommand(1) == 3, "pause");
            require(NativeBridge.serviceCommand(2) == 1, "resume");
        } finally {
            require(NativeBridge.serviceCommand(3) == 0, "stop");
        }
        require(NativeBridge.serviceState() == 0, "final stopped");

        byte[] seed = IdentityStore.load(target);
        byte[] reloaded = null;
        try {
            reloaded = IdentityStore.load(target);
            require(Arrays.equals(seed, reloaded), "keystore reload");
            require(NativeBridge.peerId(seed, id) == 0, "stored identity");
            String fingerprint = android.util.Base64.encodeToString(id, android.util.Base64.NO_WRAP);
            SharedPreferences prefs = target.getSharedPreferences("device-smoke", Context.MODE_PRIVATE);
            if ("first".equals(stage)) {
                require(prefs.edit().putString("peer", fingerprint).commit(), "save smoke reference");
            } else if ("second".equals(stage)) {
                require(fingerprint.equals(prefs.getString("peer", null)), "identity after process restart");
                require(prefs.edit().clear().commit(), "remove smoke reference");
            } else {
                throw new AssertionError("unknown smoke stage");
            }
        } finally {
            Arrays.fill(seed, (byte) 0);
            if (reloaded != null) Arrays.fill(reloaded, (byte) 0);
        }
    }
}
