#include <jni.h>
#include "im_mobile.h"

static void clear_bytes(void *memory, size_t length) {
    volatile uint8_t *p = memory;
    while (length--) {
        *p++ = 0;
    }
}

static int exact(JNIEnv *env, jbyteArray array, jsize length) {
    return array != NULL && (*env)->GetArrayLength(env, array) == length;
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_peerId(
        JNIEnv *env, jclass type, jbyteArray seed_array, jbyteArray output_array) {
    (void)type;
    if (!exact(env, seed_array, IM_SEED_LEN) || !exact(env, output_array, IM_PEER_LEN)) {
        return -1;
    }
    uint8_t seed[IM_SEED_LEN] = {0};
    uint8_t output[IM_PEER_LEN] = {0};
    (*env)->GetByteArrayRegion(env, seed_array, 0, IM_SEED_LEN, (jbyte *)seed);
    jint result = -7;
    if (!(*env)->ExceptionCheck(env)) {
        result = im_mobile_peer_id(seed, sizeof(seed), output, sizeof(output));
        (*env)->SetByteArrayRegion(env, output_array, 0, IM_PEER_LEN, (jbyte *)output);
    }
    clear_bytes(seed, sizeof(seed));
    clear_bytes(output, sizeof(output));
    return result;
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_simpleKey(
        JNIEnv *env, jclass type, jbyteArray key_array) {
    (void)type;
    if (key_array == NULL || (*env)->GetArrayLength(env, key_array) != 32) return -1;
    uint8_t key[32];
    (*env)->GetByteArrayRegion(env, key_array, 0, 32, (jbyte *)key);
    if ((*env)->ExceptionCheck(env)) return -7;
    jint result = im_simple_set_key(key, sizeof(key));
    clear_bytes(key, sizeof(key));
    return result;
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_simpleOpen(
        JNIEnv *env, jclass type, jbyteArray dir_array, jbyteArray locale_array) {
    (void)type;
    if (dir_array == NULL || locale_array == NULL) return -1;
    jsize dir_len = (*env)->GetArrayLength(env, dir_array);
    jsize locale_len = (*env)->GetArrayLength(env, locale_array);
    if (dir_len < 1 || dir_len > 4096 || locale_len > 64) return -1;
    uint8_t dir[4096];
    uint8_t locale[64];
    (*env)->GetByteArrayRegion(env, dir_array, 0, dir_len, (jbyte *)dir);
    if ((*env)->ExceptionCheck(env)) return -7;
    if (locale_len > 0) {
        (*env)->GetByteArrayRegion(env, locale_array, 0, locale_len, (jbyte *)locale);
        if ((*env)->ExceptionCheck(env)) return -7;
    }
    return im_simple_open(dir, (size_t)dir_len, locale, (size_t)locale_len);
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_simpleRequest(
        JNIEnv *env, jclass type, jbyteArray line_array, jbyteArray output_array) {
    (void)type;
    if (line_array == NULL || !exact(env, output_array, IM_SIMPLE_ANSWER_MAX)) return -1;
    jsize line_len = (*env)->GetArrayLength(env, line_array);
    if (line_len < 1 || line_len > 8192) return -1;
    uint8_t line[8192];
    uint8_t output[IM_SIMPLE_ANSWER_MAX];
    (*env)->GetByteArrayRegion(env, line_array, 0, line_len, (jbyte *)line);
    if ((*env)->ExceptionCheck(env)) return -7;
    jint result = im_simple_request(line, (size_t)line_len, output, sizeof(output));
    if (result >= 0) {
        (*env)->SetByteArrayRegion(env, output_array, 0, result, (jbyte *)output);
    }
    clear_bytes(output, sizeof(output));
    clear_bytes(line, sizeof(line));
    return result;
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_qrDecode(
        JNIEnv *env, jclass type, jbyteArray luma_array, jint width, jint height,
        jbyteArray output_array) {
    (void)type;
    if (luma_array == NULL || output_array == NULL || width < 1 || height < 1) return -1;
    jsize output_len = (*env)->GetArrayLength(env, output_array);
    if (output_len < 1 || output_len > 4096) return -1;
    if ((int64_t)(*env)->GetArrayLength(env, luma_array) != (int64_t)width * height) return -1;
    jbyte *luma = (*env)->GetByteArrayElements(env, luma_array, NULL);
    if (luma == NULL) return -7;
    uint8_t output[4096];
    jint result = im_qr_decode((const uint8_t *)luma, (size_t)width, (size_t)height, output,
                               (size_t)output_len);
    (*env)->ReleaseByteArrayElements(env, luma_array, luma, JNI_ABORT);
    if (result > 0) (*env)->SetByteArrayRegion(env, output_array, 0, result, (jbyte *)output);
    return result;
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_simpleTick(
        JNIEnv *env, jclass type, jint millis) {
    (void)env;
    (void)type;
    if (millis < 0) return -1;
    return im_simple_tick((uint32_t)millis);
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_simpleClose(
        JNIEnv *env, jclass type) {
    (void)env;
    (void)type;
    return im_simple_close();
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_simpleRestore(
        JNIEnv *env, jclass type, jbyteArray dir_array, jbyteArray code_array,
        jbyteArray output_array) {
    (void)type;
    if (dir_array == NULL || code_array == NULL || !exact(env, output_array, 256)) return -1;
    jsize dir_len = (*env)->GetArrayLength(env, dir_array);
    jsize code_len = (*env)->GetArrayLength(env, code_array);
    if (dir_len < 1 || dir_len > 4096 || code_len < 1 || code_len > 8192) return -1;
    uint8_t dir[4096];
    uint8_t code[8192];
    uint8_t output[256];
    (*env)->GetByteArrayRegion(env, dir_array, 0, dir_len, (jbyte *)dir);
    if ((*env)->ExceptionCheck(env)) return -7;
    (*env)->GetByteArrayRegion(env, code_array, 0, code_len, (jbyte *)code);
    if ((*env)->ExceptionCheck(env)) {
        clear_bytes(code, sizeof(code));
        return -7;
    }
    jint result = im_simple_restore(dir, (size_t)dir_len, code, (size_t)code_len,
                                    output, sizeof(output));
    if (result >= 0) {
        (*env)->SetByteArrayRegion(env, output_array, 0, result, (jbyte *)output);
    }
    clear_bytes(code, sizeof(code));
    return result;
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_bleOpen(
        JNIEnv *env, jclass type, jint mtu) {
    (void)env;
    (void)type;
    if (mtu < 1) return -1;
    return im_ble_open((uint32_t)mtu);
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_blePush(
        JNIEnv *env, jclass type, jint id, jbyteArray frame_array, jint length) {
    (void)type;
    if (frame_array == NULL || length < 1 || length > 512) return -1;
    if ((*env)->GetArrayLength(env, frame_array) < length) return -1;
    uint8_t frame[512];
    (*env)->GetByteArrayRegion(env, frame_array, 0, length, (jbyte *)frame);
    if ((*env)->ExceptionCheck(env)) return -7;
    return im_ble_push((int32_t)id, frame, (size_t)length);
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_blePull(
        JNIEnv *env, jclass type, jint id, jbyteArray output_array) {
    (void)type;
    if (output_array == NULL) return -1;
    jsize capacity = (*env)->GetArrayLength(env, output_array);
    if (capacity < 1 || capacity > 512) return -1;
    uint8_t output[512];
    jint result = im_ble_pull((int32_t)id, output, (size_t)capacity);
    if (result > 0) (*env)->SetByteArrayRegion(env, output_array, 0, result, (jbyte *)output);
    return result;
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_bleClose(
        JNIEnv *env, jclass type, jint id) {
    (void)env;
    (void)type;
    return im_ble_close((int32_t)id);
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_directAttach(
        JNIEnv *env, jclass type, jint fd, jboolean initiator) {
    (void)env;
    (void)type;
    return im_direct_attach((int32_t)fd, initiator ? 1 : 0);
}
