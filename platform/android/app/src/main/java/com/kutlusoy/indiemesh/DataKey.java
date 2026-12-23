package com.kutlusoy.indiemesh;

import android.content.Context;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.security.KeyStore;
import java.security.SecureRandom;
import java.util.Arrays;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/**
 * The key that seals the identity (IM-Clients: android). 32 random octets, stored
 * wrapped by an AES key of the Android Keystore that never leaves the device,
 * so a copy of the app folder alone does not open the identity.
 */
final class DataKey {
    private static final String ALIAS = "indiemesh-data-key";
    private static final String FILE = "datakey.bin";
    private static final int IV_LEN = 12;

    private DataKey() {}

    /** The key, created on first use; null when the Keystore does not work. */
    static byte[] get(Context context) {
        try {
            File file = new File(SimpleHost.dir(context), FILE);
            SecretKey wrap = wrapKey();
            if (file.exists()) {
                // A key that cannot be opened is never replaced: that would orphan the identity.
                byte[] stored = new byte[(int) file.length()];
                try (FileInputStream in = new FileInputStream(file)) {
                    if (in.read(stored) != stored.length) return null;
                }
                Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
                cipher.init(Cipher.DECRYPT_MODE, wrap, new GCMParameterSpec(128, stored, 0, IV_LEN));
                return cipher.doFinal(stored, IV_LEN, stored.length - IV_LEN);
            }
            byte[] key = new byte[32];
            new SecureRandom().nextBytes(key);
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.ENCRYPT_MODE, wrap);
            byte[] body = cipher.doFinal(key);
            byte[] iv = cipher.getIV();
            byte[] out = new byte[iv.length + body.length];
            System.arraycopy(iv, 0, out, 0, iv.length);
            System.arraycopy(body, 0, out, iv.length, body.length);
            File tmp = new File(file.getPath() + ".tmp");
            try (FileOutputStream stream = new FileOutputStream(tmp)) {
                stream.write(out);
                stream.getFD().sync();
            }
            if (!tmp.renameTo(file)) return null;
            return key;
        } catch (Exception e) {
            return null;
        }
    }

    static boolean exists(Context context) {
        return new File(SimpleHost.dir(context), FILE).exists();
    }

    private static SecretKey wrapKey() throws Exception {
        KeyStore store = KeyStore.getInstance("AndroidKeyStore");
        store.load(null);
        if (store.containsAlias(ALIAS)) {
            return (SecretKey) store.getKey(ALIAS, null);
        }
        KeyGenerator generator =
                KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
        generator.init(new KeyGenParameterSpec.Builder(
                ALIAS, KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build());
        return generator.generateKey();
    }
}
