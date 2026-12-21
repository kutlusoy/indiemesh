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

JNIEXPORT jint JNICALL Java_org_indiemesh_reference_NativeBridge_peerId(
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

JNIEXPORT jint JNICALL Java_org_indiemesh_reference_NativeBridge_exchange(
        JNIEnv *env, jclass type, jbyteArray seed_array, jbyteArray peer_array,
        jbyteArray local_array, jint local_port, jbyteArray remote_array, jint remote_port,
        jboolean receive, jbyteArray message_array, jbyteArray output_array) {
    (void)type;
    if (!exact(env, seed_array, IM_SEED_LEN) || !exact(env, peer_array, IM_PEER_LEN)
        || !exact(env, local_array, 4) || !exact(env, remote_array, 4)
        || !exact(env, output_array, IM_MESSAGE_MAX) || message_array == NULL
        || local_port < 1 || local_port > 65535 || remote_port < 1 || remote_port > 65535) {
        return -1;
    }
    jsize message_len = (*env)->GetArrayLength(env, message_array);
    if (message_len > IM_MESSAGE_MAX || (receive && message_len != 0)
        || (!receive && message_len == 0)) {
        return -1;
    }
    uint8_t seed[IM_SEED_LEN] = {0};
    uint8_t peer[IM_PEER_LEN] = {0};
    uint8_t local[4] = {0};
    uint8_t remote[4] = {0};
    uint8_t message[IM_MESSAGE_MAX] = {0};
    uint8_t output[IM_MESSAGE_MAX] = {0};
    jint result = -7;
    (*env)->GetByteArrayRegion(env, seed_array, 0, IM_SEED_LEN, (jbyte *)seed);
    if ((*env)->ExceptionCheck(env)) goto cleanup;
    (*env)->GetByteArrayRegion(env, peer_array, 0, IM_PEER_LEN, (jbyte *)peer);
    if ((*env)->ExceptionCheck(env)) goto cleanup;
    (*env)->GetByteArrayRegion(env, local_array, 0, 4, (jbyte *)local);
    if ((*env)->ExceptionCheck(env)) goto cleanup;
    (*env)->GetByteArrayRegion(env, remote_array, 0, 4, (jbyte *)remote);
    if ((*env)->ExceptionCheck(env)) goto cleanup;
    if (message_len != 0) {
        (*env)->GetByteArrayRegion(env, message_array, 0, message_len, (jbyte *)message);
        if ((*env)->ExceptionCheck(env)) goto cleanup;
    }
    result = im_mobile_service_exchange(seed, sizeof(seed), peer, sizeof(peer), local, remote,
                                (uint16_t)local_port, (uint16_t)remote_port, receive ? 1u : 0u,
                                message, (size_t)message_len, output, sizeof(output));
    (*env)->SetByteArrayRegion(env, output_array, 0, IM_MESSAGE_MAX, (jbyte *)output);
cleanup:
    clear_bytes(seed, sizeof(seed));
    clear_bytes(message, sizeof(message));
    clear_bytes(output, sizeof(output));
    clear_bytes(peer, sizeof(peer));
    return result;
}

JNIEXPORT jint JNICALL Java_org_indiemesh_reference_NativeBridge_serviceState(
        JNIEnv *env, jclass type) {
    (void)env;
    (void)type;
    return im_mobile_service_state();
}

JNIEXPORT jint JNICALL Java_org_indiemesh_reference_NativeBridge_serviceCommand(
        JNIEnv *env, jclass type, jint command) {
    (void)env;
    (void)type;
    if (command < 0 || command > 3) return -1;
    return im_mobile_service_command((uint32_t)command);
}

JNIEXPORT jint JNICALL Java_org_indiemesh_reference_NativeBridge_serviceObserve(
        JNIEnv *env, jclass type, jint battery, jint thermal, jint transport, jint flags) {
    (void)env;
    (void)type;
    return im_mobile_service_observe(battery, thermal, (uint32_t)transport, (uint32_t)flags);
}

JNIEXPORT jint JNICALL Java_org_indiemesh_reference_NativeBridge_servicePolicyReason(
        JNIEnv *env, jclass type) {
    (void)env;
    (void)type;
    return im_mobile_service_policy_reason();
}
