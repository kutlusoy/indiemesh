package com.kutlusoy.indiemesh;

import android.Manifest;
import android.app.Activity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.graphics.ImageFormat;
import android.graphics.SurfaceTexture;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CaptureRequest;
import android.hardware.camera2.params.StreamConfigurationMap;
import android.media.Image;
import android.media.ImageReader;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.SystemClock;
import android.util.Size;
import android.view.Gravity;
import android.view.Surface;
import android.view.TextureView;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;

import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;

/**
 * Reads the QR code of another person with the back camera (IM-Clients: android). The
 * picture never leaves the phone and nothing is stored; the node decodes the frames
 * (`im-simple` `qr::decode`) and the text goes back to the Add screen.
 */
public final class ScanActivity extends Activity implements TextureView.SurfaceTextureListener {
    static final String RESULT = "text";
    private static final int CAMERA = 1;
    private static final int PICTURE = 2;
    private static final int MAX_PIXELS = 1280 * 960;
    private static final long EVERY_MS = 150;

    private TextureView view;
    private TextView hint;
    private HandlerThread thread;
    private Handler handler;
    private volatile CameraDevice camera;
    private volatile CameraCaptureSession session;
    private volatile ImageReader reader;
    private volatile boolean done;
    private long last;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(Color.BLACK);
        view = new TextureView(this);
        view.setSurfaceTextureListener(this);
        root.addView(view, new FrameLayout.LayoutParams(-1, -1, Gravity.CENTER));
        hint = new TextView(this);
        hint.setTextColor(Color.WHITE);
        hint.setBackgroundColor(0x99000000);
        hint.setTextSize(18);
        int pad = (int) (16 * getResources().getDisplayMetrics().density);
        hint.setPadding(pad, pad, pad, pad);
        hint.setText(SimpleText.get(this, "simple.scan.hint"));
        LinearLayout bottom = new LinearLayout(this);
        bottom.setOrientation(LinearLayout.VERTICAL);
        LinearLayout buttons = new LinearLayout(this);
        buttons.setGravity(Gravity.CENTER);
        buttons.setPadding(pad, pad, pad, pad);
        buttons.addView(pill(SimpleText.get(this, "simple.add.picture"), v -> pickPicture()),
                new LinearLayout.LayoutParams(0, -2, 1));
        buttons.addView(pill(SimpleText.get(this, "simple.scan.paste"), v -> pasteText()),
                new LinearLayout.LayoutParams(0, -2, 1));
        bottom.addView(buttons);
        bottom.addView(hint, new LinearLayout.LayoutParams(-1, -2));
        root.addView(bottom, new FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM));
        setContentView(Edge.wrap(this, root, Color.BLACK, false));
    }

    private android.widget.Button pill(String label, android.view.View.OnClickListener action) {
        android.widget.Button button = new android.widget.Button(this);
        button.setText(label);
        button.setAllCaps(false);
        button.setTextColor(Color.BLACK);
        button.setTextSize(15);
        android.graphics.drawable.GradientDrawable shape = new android.graphics.drawable.GradientDrawable();
        shape.setColor(0xEEFFFFFF);
        shape.setCornerRadius(48);
        button.setBackground(shape);
        button.setOnClickListener(action);
        return button;
    }

    private void pickPicture() {
        Intent pick = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        pick.addCategory(Intent.CATEGORY_OPENABLE);
        pick.setType("image/*");
        startActivityForResult(pick, PICTURE);
    }

    private void pasteText() {
        android.content.ClipboardManager clipboard = getSystemService(android.content.ClipboardManager.class);
        android.content.ClipData clip = clipboard == null ? null : clipboard.getPrimaryClip();
        CharSequence text = clip == null || clip.getItemCount() == 0 ? null : clip.getItemAt(0).coerceToText(this);
        if (text == null || text.toString().trim().isEmpty()) {
            android.widget.Toast.makeText(this, SimpleText.get(this, "simple.scan.none"), android.widget.Toast.LENGTH_LONG).show();
            return;
        }
        done = true;
        setResult(RESULT_OK, new Intent().putExtra(RESULT, text.toString().trim()));
        finish();
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request != PICTURE || result != RESULT_OK || data == null || data.getData() == null) return;
        android.net.Uri uri = data.getData();
        new Thread(() -> {
            String found = Attach.qrText(this, uri);
            runOnUiThread(() -> {
                if (found == null) {
                    android.widget.Toast.makeText(this, SimpleText.get(this, "simple.scan.none"), android.widget.Toast.LENGTH_LONG).show();
                } else {
                    done = true;
                    setResult(RESULT_OK, new Intent().putExtra(RESULT, found));
                    finish();
                }
            });
        }).start();
    }

    @Override protected void onResume() {
        super.onResume();
        done = false;
        thread = new HandlerThread("indiemesh-scan");
        thread.start();
        handler = new Handler(thread.getLooper());
        if (checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
            open();
        } else {
            requestPermissions(new String[]{Manifest.permission.CAMERA}, CAMERA);
        }
    }

    @Override protected void onPause() {
        close();
        if (thread != null) {
            thread.quitSafely();
            thread = null;
        }
        super.onPause();
    }

    @Override public void onRequestPermissionsResult(int request, String[] permissions, int[] results) {
        if (request != CAMERA) return;
        if (results.length > 0 && results[0] == PackageManager.PERMISSION_GRANTED) {
            open();
        } else {
            hint.setText(SimpleText.get(this, "simple.scan.denied"));
        }
    }

    @Override public void onSurfaceTextureAvailable(SurfaceTexture texture, int width, int height) {
        open();
    }

    @Override public void onSurfaceTextureSizeChanged(SurfaceTexture texture, int width, int height) { }

    @Override public boolean onSurfaceTextureDestroyed(SurfaceTexture texture) {
        return true;
    }

    @Override public void onSurfaceTextureUpdated(SurfaceTexture texture) { }

    private synchronized void open() {
        if (camera != null || handler == null || !view.isAvailable()
                || checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
            return;
        }
        CameraManager manager = getSystemService(CameraManager.class);
        try {
            String id = null;
            Size size = null;
            for (String candidate : manager.getCameraIdList()) {
                CameraCharacteristics c = manager.getCameraCharacteristics(candidate);
                Integer facing = c.get(CameraCharacteristics.LENS_FACING);
                StreamConfigurationMap map = c.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
                if (facing == null || facing != CameraCharacteristics.LENS_FACING_BACK || map == null) continue;
                for (Size s : map.getOutputSizes(ImageFormat.YUV_420_888)) {
                    int area = s.getWidth() * s.getHeight();
                    if (area <= MAX_PIXELS && (size == null || area > size.getWidth() * size.getHeight())) size = s;
                }
                if (size != null) {
                    id = candidate;
                    break;
                }
            }
            if (id == null) {
                hint.setText(SimpleText.get(this, "simple.scan.denied"));
                return;
            }
            // The phone is held upright: the picture is shown turned, so its height is the sensor width.
            int width = getResources().getDisplayMetrics().widthPixels;
            view.setLayoutParams(new FrameLayout.LayoutParams(
                    width, width * size.getWidth() / size.getHeight(), Gravity.CENTER));
            final Size chosen = size;
            reader = ImageReader.newInstance(chosen.getWidth(), chosen.getHeight(), ImageFormat.YUV_420_888, 2);
            reader.setOnImageAvailableListener(this::frame, handler);
            manager.openCamera(id, new CameraDevice.StateCallback() {
                @Override public void onOpened(CameraDevice device) {
                    camera = device;
                    preview(device, chosen);
                }

                @Override public void onDisconnected(CameraDevice device) {
                    device.close();
                    camera = null;
                }

                @Override public void onError(CameraDevice device, int error) {
                    device.close();
                    camera = null;
                    runOnUiThread(() -> hint.setText(SimpleText.get(ScanActivity.this, "simple.scan.denied")));
                }
            }, handler);
        } catch (CameraAccessException | SecurityException | IllegalArgumentException failure) {
            hint.setText(SimpleText.get(this, "simple.scan.denied"));
        }
    }

    @SuppressWarnings("deprecation")
    private void preview(CameraDevice device, Size size) {
        try {
            SurfaceTexture texture = view.getSurfaceTexture();
            ImageReader frames = reader;
            if (texture == null || frames == null) return;
            texture.setDefaultBufferSize(size.getWidth(), size.getHeight());
            Surface shown = new Surface(texture);
            CaptureRequest.Builder request = device.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW);
            request.addTarget(shown);
            request.addTarget(frames.getSurface());
            request.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE);
            device.createCaptureSession(Arrays.asList(shown, frames.getSurface()),
                    new CameraCaptureSession.StateCallback() {
                        @Override public void onConfigured(CameraCaptureSession s) {
                            session = s;
                            try {
                                s.setRepeatingRequest(request.build(), null, handler);
                            } catch (CameraAccessException | IllegalStateException ignored) {
                                // The camera went away; leaving and coming back starts again.
                            }
                        }

                        @Override public void onConfigureFailed(CameraCaptureSession s) { }
                    }, handler);
        } catch (CameraAccessException | IllegalStateException ignored) {
            // The camera went away; leaving and coming back starts again.
        }
    }

    private void frame(ImageReader source) {
        try (Image image = source.acquireLatestImage()) {
            long now = SystemClock.elapsedRealtime();
            if (image == null || done || now - last < EVERY_MS) return;
            last = now;
            int w = image.getWidth();
            int h = image.getHeight();
            Image.Plane plane = image.getPlanes()[0];
            ByteBuffer buffer = plane.getBuffer();
            int stride = plane.getRowStride();
            byte[] luma = new byte[w * h];
            for (int y = 0; y < h; y++) {
                buffer.position(y * stride);
                buffer.get(luma, y * w, w);
            }
            byte[] text = new byte[1024];
            int n = NativeBridge.qrDecode(luma, w, h, text);
            if (n > 0) {
                done = true;
                String found = new String(text, 0, n, StandardCharsets.UTF_8);
                runOnUiThread(() -> {
                    setResult(RESULT_OK, new Intent().putExtra(RESULT, found));
                    finish();
                });
            }
        } catch (RuntimeException ignored) {
            // A frame that cannot be read is skipped.
        }
    }

    private synchronized void close() {
        if (session != null) {
            session.close();
            session = null;
        }
        if (camera != null) {
            camera.close();
            camera = null;
        }
        if (reader != null) {
            reader.close();
            reader = null;
        }
    }
}
