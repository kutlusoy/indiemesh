package org.indiemesh.reference;

import android.content.Context;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.AtomicFile;

import java.io.File;
import java.io.FileNotFoundException;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;
import java.security.KeyStore;
import java.security.SecureRandom;
import java.util.Arrays;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

final class IdentityStore {
    private static final String ALIAS = "indiemesh.identity.v1";
    private static final byte[] AAD = "IndieMesh/Android/Identity/v1".getBytes(StandardCharsets.US_ASCII);
    private static final int IV_LEN = 12;
    private static final int RECORD_LEN = 1 + IV_LEN + 32 + 16;

    static synchronized byte[] load(Context context) throws Exception {
        AtomicFile file = new AtomicFile(new File(context.getNoBackupFilesDir(), "identity.v1"));
        KeyStore store = KeyStore.getInstance("AndroidKeyStore");
        store.load(null);
        byte[] record = null;
        try {
            record = file.readFully();
        } catch (FileNotFoundException missing) {
            if (file.getBaseFile().exists() || store.containsAlias(ALIAS)) {
                throw new IllegalStateException("Identity storage unavailable", missing);
            }
        }
        if (record != null) {
            if (record.length != RECORD_LEN || record[0] != 1 || !store.containsAlias(ALIAS)) {
                throw new IllegalStateException("Identity storage invalid");
            }
            SecretKey key = (SecretKey) store.getKey(ALIAS, null);
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.DECRYPT_MODE, key, new GCMParameterSpec(128, record, 1, IV_LEN));
            cipher.updateAAD(AAD);
            byte[] seed = cipher.doFinal(record, 1 + IV_LEN, RECORD_LEN - 1 - IV_LEN);
            if (seed.length != 32) {
                Arrays.fill(seed, (byte) 0);
                throw new IllegalStateException("Identity length invalid");
            }
            return seed;
        }

        KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
        generator.init(new KeyGenParameterSpec.Builder(ALIAS,
                KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                .setKeySize(256)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setRandomizedEncryptionRequired(true)
                .build());
        SecretKey key = generator.generateKey();
        byte[] seed = new byte[32];
        boolean stored = false;
        try {
            new SecureRandom().nextBytes(seed);
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.ENCRYPT_MODE, key);
            cipher.updateAAD(AAD);
            byte[] ciphertext = cipher.doFinal(seed);
            byte[] iv = cipher.getIV();
            if (iv.length != IV_LEN || ciphertext.length != 48) {
                throw new IllegalStateException("Identity encryption invalid");
            }
            byte[] encoded = new byte[RECORD_LEN];
            encoded[0] = 1;
            System.arraycopy(iv, 0, encoded, 1, IV_LEN);
            System.arraycopy(ciphertext, 0, encoded, 1 + IV_LEN, ciphertext.length);
            FileOutputStream stream = file.startWrite();
            try {
                stream.write(encoded);
                file.finishWrite(stream);
            } catch (Exception failure) {
                file.failWrite(stream);
                throw failure;
            }
            if (!Arrays.equals(file.readFully(), encoded)) {
                throw new IllegalStateException("Identity persistence failed");
            }
            stored = true;
            return seed;
        } finally {
            if (!stored) {
                Arrays.fill(seed, (byte) 0);
            }
        }
    }

    private IdentityStore() {}
}
