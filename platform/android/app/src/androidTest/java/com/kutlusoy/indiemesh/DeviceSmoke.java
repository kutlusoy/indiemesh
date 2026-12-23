package com.kutlusoy.indiemesh;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.Context;
import android.content.SharedPreferences;
import android.os.Bundle;

import java.io.File;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;

/** On the device: the native library loads, the node starts, and the identity survives a new process. */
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

    private static String ask(String line) {
        byte[] out = new byte[NativeBridge.SIMPLE_ANSWER_MAX];
        int n = NativeBridge.simpleRequest(line.getBytes(StandardCharsets.UTF_8), out);
        require(n > 0, "answer to " + line + ": " + n);
        return new String(out, 0, n, StandardCharsets.UTF_8);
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

        File dir = new File(target.getFilesDir(), "smoke");
        require(dir.isDirectory() || dir.mkdirs(), "data folder");
        byte[] path = dir.getAbsolutePath().getBytes(StandardCharsets.UTF_8);
        require(NativeBridge.simpleRequest("version".getBytes(StandardCharsets.UTF_8),
                new byte[NativeBridge.SIMPLE_ANSWER_MAX]) == -2, "closed before open");
        require(NativeBridge.simpleOpen(path, "en".getBytes(StandardCharsets.UTF_8)) == 0, "open");
        try {
            require(ask("version").startsWith("ok\t"), "version");
            String home = ask("home");
            require(home.startsWith("ok\nstatus\t"), "home");
            String address = null;
            for (String line : home.split("\n")) {
                if (line.startsWith("address\t")) address = line.substring("address\t".length());
            }
            require(address != null && address.endsWith(".indie"), "own .indie address");
            require(NativeBridge.simpleTick(5) == 0, "tick");
            SharedPreferences prefs = target.getSharedPreferences("device-smoke", Context.MODE_PRIVATE);
            if ("first".equals(stage)) {
                require(prefs.edit().putString("address", address).commit(), "save smoke reference");
            } else if ("second".equals(stage)) {
                require(address.equals(prefs.getString("address", null)), "identity after process restart");
                require(prefs.edit().clear().commit(), "remove smoke reference");
            } else {
                throw new AssertionError("unknown smoke stage");
            }
        } finally {
            NativeBridge.simpleClose();
        }
    }
}
