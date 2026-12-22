package com.kutlusoy.indiemesh;

import android.app.Activity;
import android.os.Bundle;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.text.InputType;
import android.widget.Button;
import android.widget.ArrayAdapter;
import android.widget.Spinner;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

import java.nio.charset.StandardCharsets;
import java.net.InetAddress;
import java.net.UnknownHostException;
import java.util.Arrays;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

public final class MainActivity extends Activity {
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private TextView ownId, status, received, stats, nodeStatus, policyStatus, nearbyStatus, tcpStatus, pathStatus;
    private EditText localAddress, localPort, remoteAddress, remotePort, peerId, message;
    private Button send, receive, start, stop, pause, nearbyButton, connectTcp, manualTcp, listenTcp, advertiseTcp, renewTcp, disconnectTcp, sendTcp, receiveTcp, sendNextTcp, sendPreferredTcp, closePath;
    private CheckBox autoReconnect;
    private Spinner pathSelector;
    private long[] displayedPaths = new long[0];
    private final Handler uiHandler = new Handler(Looper.getMainLooper());
    private boolean identityReady;
    private long sentMessages, receivedMessages, sentBytes, receivedBytes, tcpSent, tcpSentBytes;

    private String versionName() {
        try {
            return getPackageManager().getPackageInfo(getPackageName(), 0).versionName;
        } catch (android.content.pm.PackageManager.NameNotFoundException e) {
            return "unknown";
        }
    }

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        ScrollView scroll = new ScrollView(this);
        LinearLayout form = new LinearLayout(this);
        form.setOrientation(LinearLayout.VERTICAL);
        int padding = (int) (16 * getResources().getDisplayMetrics().density);
        form.setPadding(padding, padding, padding, padding);
        scroll.addView(form);
        setContentView(scroll);

        TextView heading = label(form, getString(R.string.app_name));
        heading.setTextSize(24);
        label(form, "Version " + versionName());
        status = label(form, "Preparing local identity");
        section(form, "Node");
        nodeStatus = label(form, "Stopped");
        policyStatus = label(form, "");
        LinearLayout controls = new LinearLayout(this);
        form.addView(controls);
        start = new Button(this);
        start.setText("Start");
        controls.addView(start, new LinearLayout.LayoutParams(0, -2, 1));
        pause = new Button(this);
        pause.setText("Pause");
        controls.addView(pause, new LinearLayout.LayoutParams(0, -2, 1));
        stop = new Button(this);
        stop.setText("Stop");
        controls.addView(stop, new LinearLayout.LayoutParams(0, -2, 1));
        start.setOnClickListener(v -> {
            try {
                NodeService.start(this);
                if (Build.VERSION.SDK_INT >= 33
                        && checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS)
                        != android.content.pm.PackageManager.PERMISSION_GRANTED) {
                    requestPermissions(new String[]{android.Manifest.permission.POST_NOTIFICATIONS}, 1);
                }
            } catch (RuntimeException failure) {
                status.setText("Could not start node service.");
            }
        });
        pause.setOnClickListener(v -> {
            int command = NodeService.state() == NodeService.PAUSED
                    ? NodeService.CMD_RESUME : NodeService.CMD_PAUSE;
            if (!NodeService.command(command)) status.setText("Node command unavailable.");
            refreshControls();
        });
        stop.setOnClickListener(v -> {
            if (!NodeService.command(NodeService.CMD_STOP)) status.setText("Node command unavailable.");
            refreshControls();
        });
        EditText nodeName = field(form, "Local node / relay name (optional)",
                getPreferences(MODE_PRIVATE).getString("node_name", ""),
                InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
        Button saveName = new Button(this);
        saveName.setText("Save name");
        form.addView(saveName);
        saveName.setOnClickListener(v -> {
            String name = nodeName.getText().toString().trim();
            if (!validNodeName(name)) {
                nodeName.setError("Use up to 32 printable characters.");
                return;
            }
            getPreferences(MODE_PRIVATE).edit().putString("node_name", name).apply();
            nodeName.setText(name);
            nodeName.setError(null);
            Toast.makeText(this, "Name saved", Toast.LENGTH_SHORT).show();
        });
        label(form, "The name stays on this device.");
        label(form, "Local peer ID (hex)");
        ownId = label(form, "Loading");
        ownId.setTextIsSelectable(true);
        section(form, "Stats");
        stats = label(form, "");
        updateStats();
        section(form, "Mesh");
        label(form, "Nearby hints are unverified until the pinned peer authenticates. Relay forwarding is not available.");
        section(form, "Manual transfer");
        localAddress = field(form, "Local IPv4 address", "", InputType.TYPE_CLASS_TEXT);
        localPort = field(form, "Local port (UDP / TCP listener)", "37641", InputType.TYPE_CLASS_NUMBER);
        remoteAddress = field(form, "Peer IPv4 address", "", InputType.TYPE_CLASS_TEXT);
        remotePort = field(form, "Peer port (UDP / TCP connect)", "37641", InputType.TYPE_CLASS_NUMBER);
        peerId = field(form, "Expected peer ID (76 hex characters)", "", InputType.TYPE_CLASS_TEXT);
        nearbyButton = new Button(this);
        nearbyButton.setText("Find pinned peer");
        form.addView(nearbyButton);
        nearbyStatus = label(form, "No discovery running.");
        nearbyButton.setOnClickListener(v -> {
            if (NodeService.nearbyRunning()) {
                NodeService.stopNearbySearch();
            } else {
                try {
                    byte[] expected = hex(peerId.getText().toString().trim());
                    if (toHex(expected).contentEquals(ownId.getText())) {
                        status.setText("Choose another peer.");
                    } else if (!NodeService.startNearby(expected)) {
                        status.setText("Nearby unavailable. Check node and network policy.");
                    }
                } catch (IllegalArgumentException failure) {
                    status.setText("Enter the expected peer ID first.");
                }
            }
            refreshControls();
        });
        connectTcp = new Button(this);
        connectTcp.setText("Connect first Nearby hint");
        form.addView(connectTcp);
        connectTcp.setOnClickListener(v -> {
            try {
                byte[] expected = hex(peerId.getText().toString().trim());
                if (toHex(expected).contentEquals(ownId.getText())
                        || !NodeService.connectNearby(expected)) {
                    status.setText("No eligible pinned Nearby hint.");
                }
            } catch (IllegalArgumentException failure) {
                status.setText("Enter the expected peer ID first.");
            }
            refreshControls();
        });
        autoReconnect = new CheckBox(this);
        autoReconnect.setText("Reconnect manually configured TCP peer (up to 3 attempts)");
        form.addView(autoReconnect);
        listenTcp = new Button(this);
        listenTcp.setText("Listen for pinned TCP peer");
        form.addView(listenTcp);
        listenTcp.setOnClickListener(v -> manualTcp(true, false));
        advertiseTcp = new Button(this);
        advertiseTcp.setText("Advertise ID and listen (30 seconds)");
        form.addView(advertiseTcp);
        advertiseTcp.setOnClickListener(v -> new android.app.AlertDialog.Builder(this)
                .setTitle("Advertise local peer ID?")
                .setMessage("Your stable public identity will be visible on this local network. Only the configured pinned peer can authenticate.")
                .setNegativeButton("Cancel", null)
                .setPositiveButton("Advertise", (dialog, which) -> manualTcp(true, true))
                .show());
        manualTcp = new Button(this);
        manualTcp.setText("Connect pinned TCP peer");
        form.addView(manualTcp);
        manualTcp.setOnClickListener(v -> manualTcp(false, false));
        tcpStatus = label(form, "Disconnected");
        pathStatus = label(form, "");
        pathSelector = new Spinner(this);
        form.addView(pathSelector);
        closePath = new Button(this);
        closePath.setText("Close selected TCP path");
        form.addView(closePath);
        closePath.setOnClickListener(v -> {
            if (!NodeService.closePath(selectedPath())) status.setText("Path close unavailable.");
            refreshControls();
        });
        renewTcp = new Button(this);
        renewTcp.setText("Renew TCP (replace previous session)");
        form.addView(renewTcp);
        renewTcp.setOnClickListener(v -> {
            if (!NodeService.renewTcp()) status.setText("TCP renewal unavailable.");
            refreshControls();
        });
        disconnectTcp = new Button(this);
        disconnectTcp.setText("Disconnect TCP");
        form.addView(disconnectTcp);
        disconnectTcp.setOnClickListener(v -> {
            NodeService.disconnectTcp();
            refreshControls();
        });
        message = field(form, "Message (UTF-8, UDP max 4096 / TCP max 4080 bytes)", "", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE);
        send = new Button(this);
        send.setText("Send UDP");
        form.addView(send);
        receive = new Button(this);
        receive.setText("Receive UDP");
        form.addView(receive);
        sendTcp = new Button(this);
        sendTcp.setText("Send TCP on selected path");
        form.addView(sendTcp);
        sendTcp.setOnClickListener(v -> tcpExchange(false, 0));
        sendNextTcp = new Button(this);
        sendNextTcp.setText("Send TCP round-robin");
        form.addView(sendNextTcp);
        sendNextTcp.setOnClickListener(v -> tcpExchange(false, 1));
        sendPreferredTcp = new Button(this);
        sendPreferredTcp.setText("Send TCP preferred path");
        form.addView(sendPreferredTcp);
        sendPreferredTcp.setOnClickListener(v -> tcpExchange(false, 2));
        receiveTcp = new Button(this);
        receiveTcp.setText("Receive TCP on selected path");
        form.addView(receiveTcp);
        receiveTcp.setOnClickListener(v -> tcpExchange(true, 0));
        received = label(form, "");
        received.setTextIsSelectable(true);
        send.setOnClickListener(v -> exchange(false));
        receive.setOnClickListener(v -> exchange(true));
        refreshControls();
        worker.execute(() -> {
            byte[] seed = null;
            try {
                seed = IdentityStore.load(getApplicationContext());
                byte[] id = new byte[38];
                if (NativeBridge.peerId(seed, id) != 0) {
                    throw new IllegalStateException("Native identity error");
                }
                String hex = toHex(id);
                runOnUiThread(() -> {
                    if (isDestroyed()) return;
                    ownId.setText(hex);
                    identityReady = true;
                    status.setText("Identity ready. Start the node to enable direct transfers.");
                    refreshControls();
                });
            } catch (Exception | LinkageError failure) {
                runOnUiThread(() -> {
                    if (!isDestroyed()) status.setText("Identity or native library unavailable.");
                });
            } finally {
                if (seed != null) Arrays.fill(seed, (byte) 0);
            }
        });
    }

    private TextView label(LinearLayout form, String text) {
        TextView view = new TextView(this);
        view.setText(text);
        form.addView(view);
        return view;
    }

    private void section(LinearLayout form, String title) {
        TextView view = label(form, title);
        view.setTextSize(18);
        view.setTypeface(null, android.graphics.Typeface.BOLD);
        int space = (int) (16 * getResources().getDisplayMetrics().density);
        view.setPadding(0, space, 0, 0);
    }

    private void updateStats() {
        stats.setText("Confirmed UDP sends: " + sentMessages + " (" + sentBytes + " B)\n"
                + "TCP records sent (not acknowledged): " + tcpSent + " (" + tcpSentBytes + " B)\n"
                + "Authenticated receives: " + receivedMessages + " (" + receivedBytes + " B)\n"
                + "Since opening this screen");
    }

    private static boolean validNodeName(String name) {
        if (name.codePointCount(0, name.length()) > 32) return false;
        for (int i = 0; i < name.length();) {
            int cp = name.codePointAt(i);
            int type = Character.getType(cp);
            if (Character.isISOControl(cp) || type == Character.FORMAT
                    || type == Character.SURROGATE || type == Character.LINE_SEPARATOR
                    || type == Character.PARAGRAPH_SEPARATOR || type == Character.UNASSIGNED) return false;
            i += Character.charCount(cp);
        }
        return true;
    }

    private EditText field(LinearLayout form, String name, String value, int type) {
        label(form, name);
        EditText edit = new EditText(this);
        edit.setInputType(type);
        edit.setText(value);
        form.addView(edit);
        return edit;
    }

    private void refreshControls() {
        int state = NodeService.state();
        boolean busy = NodeService.busy();
        nodeStatus.setText(NodeService.label(state));
        int reason = NodeService.policyReason();
        policyStatus.setText(state == NodeService.RUNNING ? DevicePolicy.label(reason) : "");
        boolean allowed = DevicePolicy.allowsTransfer(reason);
        start.setEnabled(identityReady && state == NodeService.STOPPED && !busy);
        pause.setText(state == NodeService.PAUSED ? "Resume" : "Pause");
        pause.setEnabled(state == NodeService.RUNNING || state == NodeService.PAUSED);
        stop.setEnabled(state == NodeService.RUNNING || state == NodeService.PAUSING
                || state == NodeService.PAUSED);
        send.setEnabled(identityReady && state == NodeService.RUNNING && !busy && allowed);
        receive.setEnabled(identityReady && state == NodeService.RUNNING && !busy && allowed);
        nearbyStatus.setText(NodeService.nearbySummary());
        boolean searching = NodeService.nearbyRunning();
        nearbyButton.setText(searching ? "Stop discovery" : "Find pinned peer");
        nearbyButton.setEnabled(searching || (Build.VERSION.SDK_INT >= 34 && identityReady
                && state == NodeService.RUNNING && !busy && allowed
                && !NodeService.tcpConnected() && !NodeService.hasTcpPlan()));
        tcpStatus.setText(NodeService.tcpSummary());
        boolean connected = NodeService.tcpConnected();
        boolean tcpReady = Build.VERSION.SDK_INT >= 34 && identityReady
                && state == NodeService.RUNNING && !busy && allowed;
        boolean hint = false;
        if (searching) {
            try {
                hint = NodeService.hasNearbyCandidate(hex(peerId.getText().toString().trim()));
            } catch (IllegalArgumentException ignored) {
            }
        }
        updatePaths();
        boolean remembered = NodeService.hasTcpPlan();
        boolean addPath = connected && displayedPaths.length < PathSnapshot.CAPACITY;
        listenTcp.setText(connected ? "Listen for additional TCP path" : "Listen for pinned TCP peer");
        manualTcp.setText(connected ? "Connect additional TCP path" : "Connect pinned TCP peer");
        connectTcp.setEnabled(tcpReady && hint && !connected && !remembered);
        listenTcp.setEnabled(tcpReady && (addPath || (!connected && !remembered)));
        advertiseTcp.setEnabled(tcpReady && !connected && !remembered);
        manualTcp.setEnabled(tcpReady && (addPath || (!connected && !remembered)));
        autoReconnect.setEnabled(!remembered && !connected && !busy);
        renewTcp.setEnabled(NodeService.canRenewTcp());
        disconnectTcp.setEnabled(state == NodeService.RUNNING && (connected || busy || remembered));
        sendTcp.setEnabled(tcpReady && connected && selectedPath() >= 0);
        sendNextTcp.setEnabled(tcpReady && connected);
        sendPreferredTcp.setEnabled(tcpReady && connected);
        closePath.setEnabled(!busy && connected && selectedPath() >= 0);
        pathSelector.setEnabled(!busy && connected);
        receiveTcp.setEnabled(tcpReady && connected && selectedPath() >= 0);
        peerId.setEnabled(!searching && !connected && !busy && !remembered);
        localAddress.setEnabled(!busy && (connected || !remembered));
        remoteAddress.setEnabled(!busy && (connected || !remembered));
        localPort.setEnabled(!busy && (connected || !remembered));
        remotePort.setEnabled(!busy && (connected || !remembered));
    }

    private final Runnable refresh = new Runnable() {
        @Override public void run() {
            refreshControls();
            uiHandler.postDelayed(this, 500);
        }
    };

    @Override protected void onResume() {
        super.onResume();
        NodeService.setVisible(true);
        uiHandler.post(refresh);
    }

    @Override protected void onPause() {
        NodeService.setVisible(false);
        uiHandler.removeCallbacks(refresh);
        super.onPause();
    }

    private void exchange(boolean receiving) {
        if (!identityReady || NodeService.state() != NodeService.RUNNING) return;
        byte[] local, remote, peer, data;
        int lp, rp;
        try {
            local = ipv4(localAddress.getText().toString());
            remote = ipv4(remoteAddress.getText().toString());
            lp = port(localPort.getText().toString());
            rp = port(remotePort.getText().toString());
            peer = hex(peerId.getText().toString().trim());
            data = receiving ? new byte[0] : message.getText().toString().getBytes(StandardCharsets.UTF_8);
            if (!receiving && (data.length == 0 || data.length > 4096)) {
                Arrays.fill(data, (byte) 0);
                throw new IllegalArgumentException();
            }
        } catch (IllegalArgumentException failure) {
            status.setText("Check addresses, ports, peer ID and message length.");
            return;
        }
        received.setText("");
        status.setText(receiving ? "Waiting for the configured peer" : "Establishing authenticated connection");
        boolean accepted = NodeService.submit(() -> {
            byte[] seed = null;
            byte[] out = new byte[4096];
            try {
                seed = IdentityStore.load(getApplicationContext());
                int result = NativeBridge.exchange(seed, peer, local, lp, remote, rp, receiving, data, out);
                String info;
                String body = "";
                if (result < 0) {
                    info = "Transfer unsuccessful (code " + result + ").";
                } else if (receiving && result > 0 && result <= out.length) {
                    info = "Authenticated message received.";
                    body = new String(out, 0, result, StandardCharsets.UTF_8);
                } else if (!receiving && result == 0) {
                    info = "Peer confirmed protocol receipt.";
                } else {
                    info = "Invalid native response.";
                }
                String finalBody = body;
                runOnUiThread(() -> {
                    if (isDestroyed()) return;
                    status.setText(info);
                    received.setText(finalBody);
                    if (receiving && result > 0 && result <= out.length) {
                        receivedMessages++;
                        receivedBytes += result;
                    } else if (!receiving && result == 0) {
                        sentMessages++;
                        sentBytes += data.length;
                    }
                    updateStats();
                    refreshControls();
                });
            } catch (Exception | LinkageError failure) {
                runOnUiThread(() -> {
                    if (isDestroyed()) return;
                    status.setText("Transfer unavailable.");
                    refreshControls();
                });
            } finally {
                if (seed != null) Arrays.fill(seed, (byte) 0);
                Arrays.fill(data, (byte) 0);
                Arrays.fill(out, (byte) 0);
            }
        });
        if (!accepted) {
            Arrays.fill(data, (byte) 0);
            status.setText("Transfer blocked: " + DevicePolicy.label(NodeService.policyReason()));
        }
        refreshControls();
    }

    private void manualTcp(boolean responder, boolean advertise) {
        try {
            byte[] expected = hex(peerId.getText().toString().trim());
            if (toHex(expected).contentEquals(ownId.getText())
                    || !NodeService.manualTcp(InetAddress.getByAddress(ipv4(localAddress.getText().toString())),
                    InetAddress.getByAddress(ipv4(remoteAddress.getText().toString())),
                    port((responder ? localPort : remotePort).getText().toString()), expected, responder, advertise, autoReconnect.isChecked(), NodeService.tcpConnected())) {
                status.setText("TCP connection unavailable.");
            }
        } catch (IllegalArgumentException | UnknownHostException failure) {
            status.setText("Check the local address, peer address, port and peer ID.");
        }
        refreshControls();
    }

    private long selectedPath() {
        int index = pathSelector.getSelectedItemPosition();
        return index >= 0 && index < displayedPaths.length ? displayedPaths[index] : -1;
    }

    private void updatePaths() {
        pathStatus.setText(NodeService.pathSummary());
        long[] ids = NodeService.pathIds();
        if (Arrays.equals(ids, displayedPaths)) return;
        long selected = selectedPath();
        displayedPaths = ids;
        String[] labels = new String[ids.length];
        int index = 0;
        for (int i = 0; i < ids.length; i++) {
            labels[i] = "Path " + ids[i];
            if (ids[i] == selected) index = i;
        }
        ArrayAdapter<String> adapter = new ArrayAdapter<>(this,
                android.R.layout.simple_spinner_item, labels);
        adapter.setDropDownViewResource(android.R.layout.simple_spinner_dropdown_item);
        pathSelector.setAdapter(adapter);
        if (ids.length > 0) pathSelector.setSelection(index);
    }

    private void tcpExchange(boolean receiving, int mode) {
        long path = selectedPath();
        if (mode == 0 && path < 0) return;
        byte[] data = receiving ? new byte[0] : message.getText().toString().getBytes(StandardCharsets.UTF_8);
        if (!receiving && (data.length == 0 || data.length > 4080)) {
            Arrays.fill(data, (byte) 0);
            status.setText("Enter up to 4080 UTF-8 bytes.");
            return;
        }
        int size = data.length;
        boolean accepted = NodeService.submitTcp(() -> {
            byte[] out = new byte[4096];
            try {
                long result = receiving ? NativeBridge.tcpReceiveOn(path, out)
                        : mode == 2 ? NativeBridge.tcpSendPreferred(data)
                        : mode == 1 ? NativeBridge.tcpSendNext(data) : NativeBridge.tcpSendOn(path, data);
                String body = receiving && result > 0 && result <= 4080
                        ? new String(out, 0, (int) result, StandardCharsets.UTF_8) : "";
                runOnUiThread(() -> {
                    if (isDestroyed()) return;
                    if (receiving && result >= 0 && result <= 4080) {
                        status.setText("Authenticated TCP record received.");
                        received.setText(body);
                        receivedMessages++;
                        receivedBytes += result;
                    } else if (!receiving && result >= 0) {
                        status.setText("TCP record sent on path " + (mode != 0 ? result : path)
                                + ". Remote application receipt is unknown.");
                        tcpSent++;
                        tcpSentBytes += size;
                    } else {
                        status.setText("TCP transfer unsuccessful (code " + result + ").");
                    }
                    updateStats();
                    refreshControls();
                });
            } catch (LinkageError failure) {
                runOnUiThread(() -> {
                    if (!isDestroyed()) status.setText("TCP transfer unavailable.");
                });
            } finally {
                Arrays.fill(out, (byte) 0);
                Arrays.fill(data, (byte) 0);
            }
        });
        if (!accepted) {
            Arrays.fill(data, (byte) 0);
            status.setText("TCP transfer blocked.");
        }
        refreshControls();
    }

    private static byte[] ipv4(String value) {
        String[] parts = value.trim().split("\\.", -1);
        if (parts.length != 4) throw new IllegalArgumentException();
        byte[] out = new byte[4];
        for (int i = 0; i < 4; i++) {
            if (!parts[i].matches("[0-9]{1,3}")) throw new IllegalArgumentException();
            int octet = Integer.parseInt(parts[i]);
            if (octet > 255) throw new IllegalArgumentException();
            out[i] = (byte) octet;
        }
        return out;
    }

    private static int port(String value) {
        if (!value.trim().matches("[0-9]{1,5}")) throw new IllegalArgumentException();
        int port = Integer.parseInt(value.trim());
        if (port < 1 || port > 65535) throw new IllegalArgumentException();
        return port;
    }

    private static byte[] hex(String value) {
        if (!value.matches("[0-9a-fA-F]{76}")) throw new IllegalArgumentException();
        byte[] out = new byte[38];
        for (int i = 0; i < out.length; i++) {
            out[i] = (byte) Integer.parseInt(value.substring(2 * i, 2 * i + 2), 16);
        }
        return out;
    }

    private static String toHex(byte[] data) {
        char[] alphabet = "0123456789abcdef".toCharArray();
        char[] encoded = new char[data.length * 2];
        for (int i = 0; i < data.length; i++) {
            encoded[2 * i] = alphabet[(data[i] & 0xff) >>> 4];
            encoded[2 * i + 1] = alphabet[data[i] & 0x0f];
        }
        return new String(encoded);
    }

    @Override protected void onDestroy() {
        worker.shutdownNow();
        super.onDestroy();
    }
}
