package com.kutlusoy.indiemesh;

import android.content.Context;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Matrix;
import android.net.Uri;
import android.provider.OpenableColumns;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;

/** Gets a picked file ready for the node: a copy in the cache folder, pictures shrunk and without metadata. */
final class Attach {
    static final long MAX_FILE = 16L << 20;
    private static final int LONG_SIDE = 1280;

    private Attach() { }

    /** The folder for one copy; the file inside carries the name shown to the contact. Delete both after use. */
    static File prepare(Context context, Uri uri) throws IOException {
        String name = displayName(context, uri);
        String type = context.getContentResolver().getType(uri);
        File dir = new File(new File(context.getCacheDir(), "send"), Long.toString(System.nanoTime()));
        if (!dir.mkdirs()) throw new IOException("folder");
        boolean picture = type != null && type.startsWith("image/") && !type.equals("image/gif");
        if (picture) {
            File shrunk = new File(dir, base(name) + ".jpg");
            if (shrink(context, uri, shrunk)) return shrunk;
        }
        File copy = new File(dir, name);
        try (InputStream in = context.getContentResolver().openInputStream(uri);
             OutputStream out = new FileOutputStream(copy)) {
            byte[] chunk = new byte[16384];
            long total = 0;
            int n;
            while ((n = in.read(chunk)) > 0) {
                total += n;
                if (total > MAX_FILE) throw new IOException("size");
                out.write(chunk, 0, n);
            }
        }
        return copy;
    }

    static void clean(File file) {
        if (file == null) return;
        File dir = file.getParentFile();
        file.delete();
        if (dir != null) dir.delete();
    }

    private static boolean shrink(Context context, Uri uri, File target) {
        try {
            BitmapFactory.Options bounds = new BitmapFactory.Options();
            bounds.inJustDecodeBounds = true;
            try (InputStream in = context.getContentResolver().openInputStream(uri)) {
                BitmapFactory.decodeStream(in, null, bounds);
            }
            if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return false;
            int sample = 1;
            while (Math.max(bounds.outWidth, bounds.outHeight) / (sample * 2) >= LONG_SIDE) sample *= 2;
            BitmapFactory.Options options = new BitmapFactory.Options();
            options.inSampleSize = sample;
            Bitmap bitmap;
            try (InputStream in = context.getContentResolver().openInputStream(uri)) {
                bitmap = BitmapFactory.decodeStream(in, null, options);
            }
            if (bitmap == null) return false;
            int side = Math.max(bitmap.getWidth(), bitmap.getHeight());
            Matrix matrix = new Matrix();
            if (side > LONG_SIDE) {
                float scale = (float) LONG_SIDE / side;
                matrix.postScale(scale, scale);
            }
            matrix.postRotate(rotation(context, uri));
            Bitmap done = Bitmap.createBitmap(bitmap, 0, 0, bitmap.getWidth(), bitmap.getHeight(), matrix, true);
            try (OutputStream out = new FileOutputStream(target)) {
                done.compress(Bitmap.CompressFormat.JPEG, 85, out);
            }
            return target.length() > 0 && target.length() <= MAX_FILE;
        } catch (IOException | RuntimeException | OutOfMemoryError e) {
            return false;
        }
    }

    private static int rotation(Context context, Uri uri) {
        try (InputStream in = context.getContentResolver().openInputStream(uri)) {
            int orientation = new android.media.ExifInterface(in).getAttributeInt(
                    android.media.ExifInterface.TAG_ORIENTATION, android.media.ExifInterface.ORIENTATION_NORMAL);
            switch (orientation) {
                case android.media.ExifInterface.ORIENTATION_ROTATE_90: return 90;
                case android.media.ExifInterface.ORIENTATION_ROTATE_180: return 180;
                case android.media.ExifInterface.ORIENTATION_ROTATE_270: return 270;
                default: return 0;
            }
        } catch (IOException | RuntimeException e) {
            return 0;
        }
    }

    /** A small preview of a finished picture, or null when it is no picture. */
    static Bitmap thumbnail(String path, int pixels) {
        BitmapFactory.Options bounds = new BitmapFactory.Options();
        bounds.inJustDecodeBounds = true;
        BitmapFactory.decodeFile(path, bounds);
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null;
        int sample = 1;
        while (Math.max(bounds.outWidth, bounds.outHeight) / (sample * 2) >= pixels) sample *= 2;
        BitmapFactory.Options options = new BitmapFactory.Options();
        options.inSampleSize = sample;
        return BitmapFactory.decodeFile(path, options);
    }

    /** A small preview of a picked picture, or null when it is no picture. */
    static Bitmap thumbnail(Context context, Uri uri, int pixels) {
        try {
            BitmapFactory.Options bounds = new BitmapFactory.Options();
            bounds.inJustDecodeBounds = true;
            try (java.io.InputStream in = context.getContentResolver().openInputStream(uri)) {
                BitmapFactory.decodeStream(in, null, bounds);
            }
            if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null;
            int sample = 1;
            while (Math.max(bounds.outWidth, bounds.outHeight) / (sample * 2) >= pixels) sample *= 2;
            BitmapFactory.Options options = new BitmapFactory.Options();
            options.inSampleSize = sample;
            try (java.io.InputStream in = context.getContentResolver().openInputStream(uri)) {
                return BitmapFactory.decodeStream(in, null, options);
            }
        } catch (IOException | RuntimeException | OutOfMemoryError e) {
            return null;
        }
    }

    /** The text of the first QR code in a picture, or null. The picture is read here and not kept. */
    static String qrText(Context context, Uri uri) {
        try {
            android.graphics.BitmapFactory.Options bounds = new android.graphics.BitmapFactory.Options();
            bounds.inJustDecodeBounds = true;
            try (java.io.InputStream in = context.getContentResolver().openInputStream(uri)) {
                android.graphics.BitmapFactory.decodeStream(in, null, bounds);
            }
            int sample = 1;
            while ((bounds.outWidth / sample) * (bounds.outHeight / sample) > 3_000_000) sample *= 2;
            android.graphics.BitmapFactory.Options options = new android.graphics.BitmapFactory.Options();
            options.inSampleSize = sample;
            android.graphics.Bitmap bitmap;
            try (java.io.InputStream in = context.getContentResolver().openInputStream(uri)) {
                bitmap = android.graphics.BitmapFactory.decodeStream(in, null, options);
            }
            if (bitmap == null) return null;
            int w = bitmap.getWidth();
            int h = bitmap.getHeight();
            int[] pixels = new int[w * h];
            bitmap.getPixels(pixels, 0, w, 0, 0, w, h);
            bitmap.recycle();
            byte[] luma = new byte[w * h];
            for (int i = 0; i < luma.length; i++) {
                int p = pixels[i];
                luma[i] = (byte) ((((p >> 16) & 255) * 299 + ((p >> 8) & 255) * 587 + (p & 255) * 114) / 1000);
            }
            byte[] text = new byte[1024];
            int n = NativeBridge.qrDecode(luma, w, h, text);
            return n > 0 ? new String(text, 0, n, java.nio.charset.StandardCharsets.UTF_8) : null;
        } catch (java.io.IOException | RuntimeException | OutOfMemoryError e) {
            return null;
        }
    }
    static String displayName(Context context, Uri uri) {
        String name = null;
        try (Cursor cursor = context.getContentResolver().query(uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (cursor != null && cursor.moveToFirst()) name = cursor.getString(0);
        } catch (RuntimeException ignored) {
            // Falls back to a fixed name.
        }
        if (name == null || name.isEmpty()) name = "file";
        StringBuilder clean = new StringBuilder();
        for (int i = 0; i < name.length(); i++) {
            char c = name.charAt(i);
            clean.append(c < 32 || c == '/' || c == '\\' || c == ':' ? '_' : c);
        }
        String text = clean.toString();
        while (text.getBytes(java.nio.charset.StandardCharsets.UTF_8).length > 60) {
            int dot = text.lastIndexOf('.');
            if (dot > 1 && text.length() - dot <= 8) text = text.substring(0, dot - 1) + text.substring(dot);
            else text = text.substring(0, text.length() - 1);
        }
        return text.equals(".") || text.equals("..") ? "file" : text;
    }

    private static String base(String name) {
        int dot = name.lastIndexOf('.');
        String base = dot > 0 ? name.substring(0, dot) : name;
        while (base.getBytes(java.nio.charset.StandardCharsets.UTF_8).length > 55) base = base.substring(0, base.length() - 1);
        return base.isEmpty() ? "picture" : base;
    }
}
