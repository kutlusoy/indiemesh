package com.kutlusoy.indiemesh;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.Context;
import android.content.SharedPreferences;
import android.os.Bundle;
import java.net.InetAddress;
import java.util.Arrays;
import java.util.HashMap;
import java.util.Map;
import android.os.ParcelFileDescriptor;
import java.net.ServerSocket;
import java.net.Socket;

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
        long[] owned = {0, 7};
        require(PathSnapshot.valid(new long[]{0, -1, 7, -1}, 2, owned), "two owned paths");
        require(PathSnapshot.valid(new long[]{-1, -1, 7, -1}, 1, owned), "one retired path");
        require(!PathSnapshot.valid(new long[]{0, 0, -1, -1}, 2, owned), "duplicate path rejected");
        require(!PathSnapshot.valid(new long[]{9, -1, -1, -1}, 1, owned), "unknown path rejected");
        require(!PathSnapshot.valid(new long[]{0, -1, -1, -1}, 2, owned), "invalid count rejected");

        TcpRetry retry = new TcpRetry();
        retry.disconnected(100);
        require(!retry.take(1099) && retry.take(1100), "first reconnect backoff");
        retry.disconnected(2000);
        require(!retry.take(3999) && retry.take(4000), "second reconnect backoff");
        retry.connected();
        retry.disconnected(5000);
        require(!retry.take(8999) && retry.take(9000), "third reconnect backoff");
        retry.disconnected(10000);
        require(retry.exhausted() && !retry.take(100000), "bounded reconnect budget");
        retry.reset();
        retry.disconnected(0);
        require(retry.take(1000), "explicit renewal resets budget");

        Context target = getTargetContext();
        require("com.kutlusoy.indiemesh.debug".equals(target.getPackageName()), "target package");
        require("IndieMesh (Debug)".contentEquals(target.getApplicationInfo()
                .loadLabel(target.getPackageManager())), "label");
        byte[] vector = hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60");
        byte[] expected = hex("002408011220d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");
        byte[] id = new byte[38];
        require(NativeBridge.peerId(vector, id) == 0 && Arrays.equals(expected, id), "JNI identity vector");
        require(NativeBridge.peerId(new byte[31], id) == -1, "invalid seed");
        Map<String, byte[]> attributes = new HashMap<>();
        attributes.put("v", new byte[]{'1'});
        attributes.put("id", expected);
        require(NearbyDiscovery.matchesPinned(attributes, expected), "matching discovery TXT");
        String identityHex = NearbyDiscovery.encodeHex(expected);
        require(identityHex.equals("002408011220d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"),
                "canonical identity hex");
        attributes.put("id", identityHex.getBytes(java.nio.charset.StandardCharsets.US_ASCII));
        require(NearbyDiscovery.matchesPinned(attributes, expected), "hex discovery identity");
        attributes.put("id", identityHex.toUpperCase(java.util.Locale.ROOT)
                .getBytes(java.nio.charset.StandardCharsets.US_ASCII));
        require(!NearbyDiscovery.matchesPinned(attributes, expected), "noncanonical identity rejected");
        attributes.put("id", expected);
        attributes.put("v", new byte[]{'2'});
        require(!NearbyDiscovery.matchesPinned(attributes, expected), "wrong discovery version");
        attributes.put("v", new byte[]{'1'});
        require(!NearbyDiscovery.matchesPinned(attributes, new byte[38]), "wrong discovery peer");
        InetAddress local = InetAddress.getByAddress(new byte[]{10, 0, 0, 1});
        require(NearbyDiscovery.onSubnet(InetAddress.getByAddress(new byte[]{10, 0, 0, 2}), local, 24),
                "on-link discovery address");
        require(!NearbyDiscovery.onSubnet(InetAddress.getByAddress(new byte[]{10, 0, 1, 2}), local, 24),
                "off-link discovery address");
        require(!NearbyDiscovery.onSubnet(InetAddress.getByAddress(new byte[]{10, 0, 0, (byte) 255}), local, 24),
                "broadcast discovery address");
        require(NativeBridge.serviceState() == 0, "initial stopped");
        require(DevicePolicy.allowsSession(15), "pacing retains session");
        require(!DevicePolicy.allowsSession(14) && !DevicePolicy.allowsSession(8),
                "budget and metering deny session");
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
        InetAddress loopback = InetAddress.getByAddress(new byte[]{127, 0, 0, 1});
        try (ServerSocket listener = new ServerSocket(0, 1, loopback);
             Socket client = new Socket(loopback, listener.getLocalPort());
             Socket server = listener.accept();
             ParcelFileDescriptor pfd = ParcelFileDescriptor.fromSocket(client)) {
            require(NativeBridge.tcpOpen(pfd.getFd(), vector, expected, false) == -8,
                    "TCP socket denied while stopped");
            require(NativeBridge.tcpAttach(pfd.getFd(), vector, expected, false) == -8,
                    "TCP attach denied while stopped");
            server.setSoTimeout(2000);
            client.getOutputStream().write(42);
            require(server.getInputStream().read() == 42, "original socket ownership preserved");
        }
        require(NativeBridge.tcpConnected() == 0, "TCP remains closed");
        long[] paths = {0, 0, 0, 0};
        require(NativeBridge.tcpPaths(paths) == 0, "no live paths");
        for (long path : paths) require(path == -1, "empty path sentinel");
        require(NativeBridge.tcpPaths(new long[3]) == -1, "invalid path snapshot size");
        long[] quality = new long[PathQualitySnapshot.LENGTH];
        require(NativeBridge.tcpQuality(quality) == 0, "empty quality snapshot");
        for (long value : quality) require(value == -1, "empty quality sentinel");
        require(NativeBridge.tcpQuality(new long[39]) == -1, "invalid quality size");
        require(PathQualitySnapshot.valid(quality, 0, new long[0]), "valid empty quality");
        long[] sample = quality.clone();
        System.arraycopy(new long[]{9, 100, 2, 3, 500, 600, 0, 0, 1, -1}, 0, sample, 0, 10);
        require(PathQualitySnapshot.valid(sample, 1, new long[]{9}), "valid quality row");
        require(PathQualitySnapshot.describe(sample, 9).contains("Local write: not measured"),
                "unknown estimate displayed");
        require(!PathQualitySnapshot.valid(sample, 1, new long[]{8}), "unowned quality rejected");
        sample[2] = -1;
        require(!PathQualitySnapshot.valid(sample, 1, new long[]{9}), "invalid counter rejected");
        require(NativeBridge.tcpClosePath(-1) == -1, "invalid path ID");
        require(NativeBridge.tcpClosePath(0) == -10, "missing path");
        require(NativeBridge.tcpSendOn(-1, new byte[]{42}) == -1, "invalid send path");
        require(NativeBridge.tcpSendOn(0, new byte[]{42}) == -8, "selected send denied");
        require(NativeBridge.tcpSendNext(new byte[]{42}) == -8, "round-robin send denied");
        require(NativeBridge.tcpSendPreferred(new byte[]{42}) == -8, "preferred send denied");
        require(NativeBridge.tcpSendPreferred(new byte[0]) == -1, "invalid preferred send");
        Arrays.fill(output, (byte) 0xff);
        require(NativeBridge.tcpReceiveOn(-1, output) == -1, "invalid receive path");
        for (byte value : output) require(value == 0, "invalid path output cleared");
        Arrays.fill(output, (byte) 0xff);
        require(NativeBridge.tcpReceiveOn(0, output) == -8, "selected receive denied");
        for (byte value : output) require(value == 0, "selected receive output cleared");
        Arrays.fill(output, (byte) 0xff);
        require(NativeBridge.tcpReceive(output) == -8, "TCP receive denied");
        for (byte value : output) require(value == 0, "TCP output cleared");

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
