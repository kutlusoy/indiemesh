package org.indiemesh.reference;

import android.app.Activity;
import android.os.Bundle;
import android.text.InputType;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

public final class MainActivity extends Activity {
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private TextView ownId, status, received;
    private EditText localAddress, localPort, remoteAddress, remotePort, peerId, message;
    private Button send, receive;
    private boolean identityReady;

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        ScrollView scroll = new ScrollView(this);
        LinearLayout form = new LinearLayout(this);
        form.setOrientation(LinearLayout.VERTICAL);
        int padding = (int) (16 * getResources().getDisplayMetrics().density);
        form.setPadding(padding, padding, padding, padding);
        scroll.addView(form);
        setContentView(scroll);

        TextView heading = label(form, "IndieMesh");
        heading.setTextSize(24);
        label(form, "Local peer ID (hex)");
        ownId = label(form, "Loading");
        ownId.setTextIsSelectable(true);
        localAddress = field(form, "Local IPv4 address", "", InputType.TYPE_CLASS_TEXT);
        localPort = field(form, "Local UDP port", "37641", InputType.TYPE_CLASS_NUMBER);
        remoteAddress = field(form, "Peer IPv4 address", "", InputType.TYPE_CLASS_TEXT);
        remotePort = field(form, "Peer UDP port", "37641", InputType.TYPE_CLASS_NUMBER);
        peerId = field(form, "Expected peer ID (76 hex characters)", "", InputType.TYPE_CLASS_TEXT);
        message = field(form, "Message (UTF-8, max 4096 bytes)", "", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE);
        send = new Button(this);
        send.setText("Send");
        form.addView(send);
        receive = new Button(this);
        receive.setText("Receive");
        form.addView(receive);
        status = label(form, "Preparing local identity");
        received = label(form, "");
        received.setTextIsSelectable(true);
        send.setOnClickListener(v -> exchange(false));
        receive.setOnClickListener(v -> exchange(true));
        setBusy(true);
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
                    status.setText("Ready. Start Receive on the peer first.");
                    setBusy(false);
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

    private EditText field(LinearLayout form, String name, String value, int type) {
        label(form, name);
        EditText edit = new EditText(this);
        edit.setInputType(type);
        edit.setText(value);
        form.addView(edit);
        return edit;
    }

    private void setBusy(boolean busy) {
        send.setEnabled(!busy && identityReady);
        receive.setEnabled(!busy && identityReady);
    }

    private void exchange(boolean receiving) {
        if (!identityReady) return;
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
        setBusy(true);
        received.setText("");
        status.setText(receiving ? "Waiting for the configured peer" : "Establishing authenticated connection");
        worker.execute(() -> {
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
                    setBusy(false);
                });
            } catch (Exception | LinkageError failure) {
                runOnUiThread(() -> {
                    if (isDestroyed()) return;
                    status.setText("Transfer unavailable.");
                    setBusy(false);
                });
            } finally {
                if (seed != null) Arrays.fill(seed, (byte) 0);
                Arrays.fill(data, (byte) 0);
                Arrays.fill(out, (byte) 0);
            }
        });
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
