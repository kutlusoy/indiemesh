package com.kutlusoy.indiemesh;

import android.annotation.SuppressLint;
import android.bluetooth.BluetoothAdapter;
import android.bluetooth.BluetoothDevice;
import android.bluetooth.BluetoothGatt;
import android.bluetooth.BluetoothGattCallback;
import android.bluetooth.BluetoothGattCharacteristic;
import android.bluetooth.BluetoothGattDescriptor;
import android.bluetooth.BluetoothGattServer;
import android.bluetooth.BluetoothGattServerCallback;
import android.bluetooth.BluetoothGattService;
import android.bluetooth.BluetoothManager;
import android.bluetooth.BluetoothProfile;
import android.bluetooth.le.AdvertiseCallback;
import android.bluetooth.le.AdvertiseData;
import android.bluetooth.le.AdvertiseSettings;
import android.bluetooth.le.BluetoothLeAdvertiser;
import android.bluetooth.le.BluetoothLeScanner;
import android.bluetooth.le.ScanCallback;
import android.bluetooth.le.ScanFilter;
import android.bluetooth.le.ScanResult;
import android.bluetooth.le.ScanSettings;
import android.content.Context;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.ParcelUuid;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.UUID;

/**
 * BLE as a carrier of IndieMesh links (IM-Radio: BLE). One GATT service: the peer writes frames
 * to RX, this side notifies frames on TX. Both roles run at once (advertiser and scanner, server
 * and client). The node sees every connection as one radio port; the identity is decided by the
 * node's handshake, never by the BLE address. No payload is advertised except the service id.
 */
@SuppressLint("MissingPermission")
final class Ble {
    static final UUID SERVICE = UUID.fromString("6d1c0a40-8f1e-4c3b-9a52-7e3b1c0d4f11");
    static final UUID RX = UUID.fromString("6d1c0a40-8f1e-4c3b-9a52-7e3b1c0d4f12");
    static final UUID TX = UUID.fromString("6d1c0a40-8f1e-4c3b-9a52-7e3b1c0d4f13");
    private static final UUID CCCD = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb");
    /** Connections at once, both roles together. */
    private static final int MAX = 4;
    private static final int WANT_MTU = 247;
    private static final long PUMP_MS = 15;
    private static final long RETRY_MS = 30_000;

    /** One connection to a peer, in either role. */
    private static final class Conn {
        final BluetoothDevice device;
        BluetoothGatt gatt;
        BluetoothGattCharacteristic rx;
        BluetoothGattCharacteristic tx;
        int id;
        int mtu = 23;
        boolean busy;
        boolean central;

        Conn(BluetoothDevice device, boolean central) {
            this.device = device;
            this.central = central;
        }
    }

    private final Context context;
    private final HandlerThread thread = new HandlerThread("indiemesh-ble");
    private final Handler handler;
    private final Map<String, Conn> conns = new HashMap<>();
    private final Map<String, Long> tried = new HashMap<>();
    private BluetoothGattServer server;
    private BluetoothLeAdvertiser advertiser;
    private BluetoothLeScanner scanner;
    private boolean running;
    private String status = "";

    Ble(Context context) {
        this.context = context.getApplicationContext();
        thread.start();
        handler = new Handler(thread.getLooper());
    }

    /** What the person sees: empty when running, else a short reason key suffix. */
    synchronized String status() {
        return status;
    }

    synchronized boolean running() {
        return running;
    }

    synchronized void start() {
        if (running) return;
        BluetoothManager manager = (BluetoothManager) context.getSystemService(Context.BLUETOOTH_SERVICE);
        BluetoothAdapter adapter = manager == null ? null : manager.getAdapter();
        if (adapter == null || !context.getPackageManager().hasSystemFeature("android.hardware.bluetooth_le")) {
            status = "unsupported";
            return;
        }
        if (!adapter.isEnabled()) {
            status = "off";
            return;
        }
        if (!Nearby.hasBlePermissions(context)) {
            status = "permission";
            return;
        }
        try {
            server = manager.openGattServer(context, serverCallback);
            if (server == null) {
                status = "unsupported";
                return;
            }
            BluetoothGattService service = new BluetoothGattService(SERVICE, BluetoothGattService.SERVICE_TYPE_PRIMARY);
            service.addCharacteristic(new BluetoothGattCharacteristic(RX,
                    BluetoothGattCharacteristic.PROPERTY_WRITE | BluetoothGattCharacteristic.PROPERTY_WRITE_NO_RESPONSE,
                    BluetoothGattCharacteristic.PERMISSION_WRITE));
            BluetoothGattCharacteristic tx = new BluetoothGattCharacteristic(TX,
                    BluetoothGattCharacteristic.PROPERTY_NOTIFY, BluetoothGattCharacteristic.PERMISSION_READ);
            tx.addDescriptor(new BluetoothGattDescriptor(CCCD,
                    BluetoothGattDescriptor.PERMISSION_READ | BluetoothGattDescriptor.PERMISSION_WRITE));
            service.addCharacteristic(tx);
            server.addService(service);
            advertiser = adapter.getBluetoothLeAdvertiser();
            if (advertiser != null) {
                advertiser.startAdvertising(
                        new AdvertiseSettings.Builder()
                                .setAdvertiseMode(AdvertiseSettings.ADVERTISE_MODE_LOW_LATENCY)
                                .setConnectable(true).setTimeout(0).build(),
                        new AdvertiseData.Builder().setIncludeDeviceName(false)
                                .addServiceUuid(new ParcelUuid(SERVICE)).build(),
                        advertiseCallback);
            }
            scanner = adapter.getBluetoothLeScanner();
            if (scanner != null) {
                List<ScanFilter> filters = new ArrayList<>();
                filters.add(new ScanFilter.Builder().setServiceUuid(new ParcelUuid(SERVICE)).build());
                scanner.startScan(filters,
                        new ScanSettings.Builder().setScanMode(ScanSettings.SCAN_MODE_LOW_POWER).build(),
                        scanCallback);
            }
        } catch (RuntimeException e) {
            stopNow();
            status = "failed";
            return;
        }
        running = true;
        status = "";
        handler.postDelayed(pump, PUMP_MS);
    }

    synchronized void stop() {
        stopNow();
        status = "";
    }

    private void stopNow() {
        running = false;
        handler.removeCallbacks(pump);
        try {
            if (scanner != null) scanner.stopScan(scanCallback);
            if (advertiser != null) advertiser.stopAdvertising(advertiseCallback);
        } catch (RuntimeException ignored) {
            // The adapter may have been switched off already.
        }
        scanner = null;
        advertiser = null;
        for (Conn conn : new ArrayList<>(conns.values())) drop(conn);
        if (server != null) {
            try {
                server.close();
            } catch (RuntimeException ignored) {
                // Nothing left to release.
            }
            server = null;
        }
    }

    private void drop(Conn conn) {
        if (conn.id > 0) NativeBridge.bleClose(conn.id);
        conns.remove(conn.device.getAddress());
        if (conn.gatt != null) {
            try {
                conn.gatt.close();
            } catch (RuntimeException ignored) {
                // Already closed.
            }
        } else if (server != null) {
            try {
                server.cancelConnection(conn.device);
            } catch (RuntimeException ignored) {
                // Already gone.
            }
        }
    }

    /** Moves frames between the node and the connections; no work while there is none. */
    private final Runnable pump = new Runnable() {
        @Override public void run() {
            synchronized (Ble.this) {
                if (!running) return;
                byte[] out = new byte[512];
                for (Conn conn : new ArrayList<>(conns.values())) {
                    if (conn.id <= 0 || conn.busy) continue;
                    int n = NativeBridge.blePull(conn.id, out);
                    if (n == -2) {
                        drop(conn);
                    } else if (n > 0) {
                        send(conn, java.util.Arrays.copyOf(out, n));
                    }
                }
                handler.postDelayed(this, PUMP_MS);
            }
        }
    };

    @SuppressWarnings("deprecation")
    private void send(Conn conn, byte[] frame) {
        conn.busy = true;
        boolean ok;
        try {
            if (conn.central) {
                conn.rx.setWriteType(BluetoothGattCharacteristic.WRITE_TYPE_DEFAULT);
                conn.rx.setValue(frame);
                ok = conn.gatt.writeCharacteristic(conn.rx);
            } else {
                conn.tx.setValue(frame);
                ok = server != null && server.notifyCharacteristicChanged(conn.device, conn.tx, false);
            }
        } catch (RuntimeException e) {
            ok = false;
        }
        // A frame the stack refused is lost like a frame on the air; the link repeats what it needs.
        if (!ok) conn.busy = false;
    }

    /** The connection is ready for frames: open the channel with the payload size of its MTU. */
    private void ready(Conn conn) {
        if (conn.id > 0) return;
        int id = NativeBridge.bleOpen(Math.max(20, conn.mtu - 3));
        if (id > 0) conn.id = id;
        else drop(conn);
    }

    private final AdvertiseCallback advertiseCallback = new AdvertiseCallback() {
        @Override public void onStartFailure(int errorCode) {
            synchronized (Ble.this) {
                if (status.isEmpty()) status = "advertise";
            }
        }
    };

    private final ScanCallback scanCallback = new ScanCallback() {
        @Override public void onScanResult(int type, ScanResult result) {
            synchronized (Ble.this) {
                if (!running || conns.size() >= MAX) return;
                BluetoothDevice device = result.getDevice();
                String address = device.getAddress();
                long now = System.currentTimeMillis();
                Long last = tried.get(address);
                if (conns.containsKey(address) || (last != null && now - last < RETRY_MS)) return;
                if (tried.size() > 64) tried.clear();
                tried.put(address, now);
                Conn conn = new Conn(device, true);
                conns.put(address, conn);
                conn.gatt = device.connectGatt(context, false, clientCallback, android.bluetooth.BluetoothDevice.TRANSPORT_LE);
                if (conn.gatt == null) conns.remove(address);
            }
        }
    };

    private final BluetoothGattCallback clientCallback = new BluetoothGattCallback() {
        @Override public void onConnectionStateChange(BluetoothGatt gatt, int state, int newState) {
            synchronized (Ble.this) {
                Conn conn = conns.get(gatt.getDevice().getAddress());
                if (conn == null || conn.gatt != gatt) {
                    gatt.close();
                    return;
                }
                if (newState == BluetoothProfile.STATE_CONNECTED) {
                    if (!gatt.requestMtu(WANT_MTU)) gatt.discoverServices();
                } else {
                    drop(conn);
                }
            }
        }

        @Override public void onMtuChanged(BluetoothGatt gatt, int mtu, int state) {
            synchronized (Ble.this) {
                Conn conn = conns.get(gatt.getDevice().getAddress());
                if (conn != null && state == BluetoothGatt.GATT_SUCCESS) conn.mtu = mtu;
                gatt.discoverServices();
            }
        }

        @Override public void onServicesDiscovered(BluetoothGatt gatt, int state) {
            synchronized (Ble.this) {
                Conn conn = conns.get(gatt.getDevice().getAddress());
                if (conn == null) return;
                BluetoothGattService service = gatt.getService(SERVICE);
                if (state != BluetoothGatt.GATT_SUCCESS || service == null) {
                    drop(conn);
                    return;
                }
                conn.rx = service.getCharacteristic(RX);
                conn.tx = service.getCharacteristic(TX);
                BluetoothGattDescriptor cccd = conn.tx == null ? null : conn.tx.getDescriptor(CCCD);
                if (conn.rx == null || cccd == null || !gatt.setCharacteristicNotification(conn.tx, true)) {
                    drop(conn);
                    return;
                }
                writeDescriptor(gatt, cccd);
            }
        }

        @Override public void onDescriptorWrite(BluetoothGatt gatt, BluetoothGattDescriptor descriptor, int state) {
            synchronized (Ble.this) {
                Conn conn = conns.get(gatt.getDevice().getAddress());
                if (conn == null) return;
                if (state == BluetoothGatt.GATT_SUCCESS) ready(conn);
                else drop(conn);
            }
        }

        @Override public void onCharacteristicWrite(BluetoothGatt gatt, BluetoothGattCharacteristic c, int state) {
            synchronized (Ble.this) {
                Conn conn = conns.get(gatt.getDevice().getAddress());
                if (conn != null) conn.busy = false;
            }
        }

        @SuppressWarnings("deprecation")
        @Override public void onCharacteristicChanged(BluetoothGatt gatt, BluetoothGattCharacteristic c) {
            received(gatt.getDevice().getAddress(), c.getValue());
        }

        @Override public void onCharacteristicChanged(BluetoothGatt gatt, BluetoothGattCharacteristic c, byte[] value) {
            received(gatt.getDevice().getAddress(), value);
        }
    };

    @SuppressWarnings("deprecation")
    private void writeDescriptor(BluetoothGatt gatt, BluetoothGattDescriptor cccd) {
        cccd.setValue(BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE);
        gatt.writeDescriptor(cccd);
    }

    private void received(String address, byte[] value) {
        int id;
        synchronized (this) {
            Conn conn = conns.get(address);
            id = conn == null ? 0 : conn.id;
        }
        if (id > 0 && value != null && value.length > 0 && value.length <= 512) {
            NativeBridge.blePush(id, value, value.length);
        }
    }

    private final BluetoothGattServerCallback serverCallback = new BluetoothGattServerCallback() {
        @Override public void onConnectionStateChange(BluetoothDevice device, int state, int newState) {
            synchronized (Ble.this) {
                String address = device.getAddress();
                Conn conn = conns.get(address);
                if (newState == BluetoothProfile.STATE_CONNECTED) {
                    if (conn == null && conns.size() < MAX && running) {
                        Conn added = new Conn(device, false);
                        added.tx = server.getService(SERVICE).getCharacteristic(TX);
                        conns.put(address, added);
                    } else if (conn == null && server != null) {
                        server.cancelConnection(device);
                    }
                } else if (conn != null && !conn.central) {
                    drop(conn);
                }
            }
        }

        @Override public void onMtuChanged(BluetoothDevice device, int mtu) {
            synchronized (Ble.this) {
                Conn conn = conns.get(device.getAddress());
                if (conn != null && !conn.central && conn.id <= 0) conn.mtu = mtu;
            }
        }

        @Override public void onDescriptorWriteRequest(BluetoothDevice device, int requestId,
                BluetoothGattDescriptor descriptor, boolean prepared, boolean responseNeeded, int offset, byte[] value) {
            synchronized (Ble.this) {
                if (responseNeeded && server != null) {
                    server.sendResponse(device, requestId, BluetoothGatt.GATT_SUCCESS, offset, value);
                }
                Conn conn = conns.get(device.getAddress());
                boolean on = value != null && value.length == 2 && value[0] == 1 && value[1] == 0;
                if (conn != null && !conn.central && on) ready(conn);
            }
        }

        @Override public void onCharacteristicWriteRequest(BluetoothDevice device, int requestId,
                BluetoothGattCharacteristic c, boolean prepared, boolean responseNeeded, int offset, byte[] value) {
            synchronized (Ble.this) {
                if (responseNeeded && server != null) {
                    server.sendResponse(device, requestId, BluetoothGatt.GATT_SUCCESS, offset, value);
                }
            }
            received(device.getAddress(), value);
        }

        @Override public void onNotificationSent(BluetoothDevice device, int state) {
            synchronized (Ble.this) {
                Conn conn = conns.get(device.getAddress());
                if (conn != null) conn.busy = false;
            }
        }
    };
}
