#define _GNU_SOURCE
#include <jni.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <sys/socket.h>
#include <unistd.h>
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

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_exchange(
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

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_serviceState(
        JNIEnv *env, jclass type) {
    (void)env;
    (void)type;
    return im_mobile_service_state();
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_serviceCommand(
        JNIEnv *env, jclass type, jint command) {
    (void)env;
    (void)type;
    if (command < 0 || command > 3) return -1;
    return im_mobile_service_command((uint32_t)command);
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_serviceObserve(
        JNIEnv *env, jclass type, jint battery, jint thermal, jint transport, jint flags) {
    (void)env;
    (void)type;
    return im_mobile_service_observe(battery, thermal, (uint32_t)transport, (uint32_t)flags);
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_servicePolicyReason(
        JNIEnv *env, jclass type) {
    (void)env;
    (void)type;
    return im_mobile_service_policy_reason();
}

static jlong tcp_open(JNIEnv *env, jint fd, jbyteArray seed_array, jbyteArray peer_array,
                      jboolean responder, int attach) {
    if (fd < 0 || !exact(env, seed_array, IM_SEED_LEN) || !exact(env, peer_array, IM_PEER_LEN)) {
        return -1;
    }
    uint8_t seed[IM_SEED_LEN] = {0};
    uint8_t peer[IM_PEER_LEN] = {0};
    jlong result = -7;
    (*env)->GetByteArrayRegion(env, seed_array, 0, IM_SEED_LEN, (jbyte *)seed);
    if ((*env)->ExceptionCheck(env)) goto cleanup_tcp_open;
    (*env)->GetByteArrayRegion(env, peer_array, 0, IM_PEER_LEN, (jbyte *)peer);
    if ((*env)->ExceptionCheck(env)) goto cleanup_tcp_open;
    int owned = fcntl(fd, F_DUPFD_CLOEXEC, 0);
    if (owned < 0) {
        result = -3;
        goto cleanup_tcp_open;
    }
    int protocol = 0;
    socklen_t protocol_len = sizeof(protocol);
    struct sockaddr_storage remote;
    socklen_t remote_len = sizeof(remote);
    if (getsockopt(owned, SOL_SOCKET, SO_PROTOCOL, &protocol, &protocol_len) != 0
            || protocol != IPPROTO_TCP
            || getpeername(owned, (struct sockaddr *)&remote, &remote_len) != 0
            || (remote.ss_family != AF_INET && remote.ss_family != AF_INET6)) {
        close(owned);
        result = -1;
        goto cleanup_tcp_open;
    }
    result = attach
            ? im_mobile_tcp_attach_owned(owned, seed, sizeof(seed), peer, sizeof(peer), responder ? 1u : 0u)
            : im_mobile_tcp_open_owned(owned, seed, sizeof(seed), peer, sizeof(peer), responder ? 1u : 0u);
cleanup_tcp_open:
    clear_bytes(seed, sizeof(seed));
    clear_bytes(peer, sizeof(peer));
    return result;
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_tcpOpen(
        JNIEnv *env, jclass type, jint fd, jbyteArray seed_array, jbyteArray peer_array,
        jboolean responder) {
    (void)type;
    return (jint)tcp_open(env, fd, seed_array, peer_array, responder, 0);
}

JNIEXPORT jlong JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_tcpAttach(
        JNIEnv *env, jclass type, jint fd, jbyteArray seed_array, jbyteArray peer_array,
        jboolean responder) {
    (void)type;
    return tcp_open(env, fd, seed_array, peer_array, responder, 1);
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_tcpConnected(
        JNIEnv *env, jclass type) {
    (void)env;
    (void)type;
    return im_mobile_tcp_connected();
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_tcpClose(
        JNIEnv *env, jclass type) {
    (void)env;
    (void)type;
    return im_mobile_tcp_close();
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_tcpSend(
        JNIEnv *env, jclass type, jbyteArray data) {
    (void)type;
    if (data == NULL) return -1;
    jsize len = (*env)->GetArrayLength(env, data);
    if (len <= 0 || len > IM_TCP_MESSAGE_MAX) return -1;
    uint8_t buffer[IM_TCP_MESSAGE_MAX] = {0};
    (*env)->GetByteArrayRegion(env, data, 0, len, (jbyte *)buffer);
    jint result = -7;
    if (!(*env)->ExceptionCheck(env)) result = im_mobile_tcp_send(buffer, (size_t)len);
    clear_bytes(buffer, sizeof(buffer));
    return result;
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_tcpReceive(
        JNIEnv *env, jclass type, jbyteArray data) {
    (void)type;
    if (!exact(env, data, IM_MESSAGE_MAX)) return -1;
    uint8_t buffer[IM_MESSAGE_MAX] = {0};
    jint result = im_mobile_tcp_receive(buffer, sizeof(buffer));
    (*env)->SetByteArrayRegion(env, data, 0, IM_MESSAGE_MAX, (jbyte *)buffer);
    clear_bytes(buffer, sizeof(buffer));
    return result;
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_tcpPaths(
        JNIEnv *env, jclass type, jlongArray paths) {
    (void)type;
    if (paths == NULL || (*env)->GetArrayLength(env, paths) != IM_TCP_PATH_MAX) return -1;
    int64_t ids[IM_TCP_PATH_MAX] = {-1, -1, -1, -1};
    jlong java_ids[IM_TCP_PATH_MAX];
    jint result = im_mobile_tcp_paths(ids, IM_TCP_PATH_MAX);
    for (size_t i = 0; i < IM_TCP_PATH_MAX; i++) java_ids[i] = (jlong)ids[i];
    (*env)->SetLongArrayRegion(env, paths, 0, IM_TCP_PATH_MAX, java_ids);
    return result;
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_tcpQuality(
        JNIEnv *env, jclass type, jlongArray output) {
    (void)type;
    if (output == NULL || (*env)->GetArrayLength(env, output) != IM_TCP_QUALITY_LEN) return -1;
    int64_t values[IM_TCP_QUALITY_LEN];
    jlong java_values[IM_TCP_QUALITY_LEN];
    jint result = im_mobile_tcp_quality(values, IM_TCP_QUALITY_LEN);
    for (size_t i = 0; i < IM_TCP_QUALITY_LEN; i++) java_values[i] = (jlong)values[i];
    (*env)->SetLongArrayRegion(env, output, 0, IM_TCP_QUALITY_LEN, java_values);
    return result;
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_tcpClosePath(
        JNIEnv *env, jclass type, jlong id) {
    (void)env;
    (void)type;
    return im_mobile_tcp_close_path((int64_t)id);
}

static jlong tcp_send_path(JNIEnv *env, jlong id, jbyteArray data, int mode) {
    if (data == NULL || (mode == 0 && id < 0)) return -1;
    jsize len = (*env)->GetArrayLength(env, data);
    if (len <= 0 || len > IM_TCP_MESSAGE_MAX) return -1;
    uint8_t buffer[IM_TCP_MESSAGE_MAX] = {0};
    (*env)->GetByteArrayRegion(env, data, 0, len, (jbyte *)buffer);
    jlong result = -7;
    if (!(*env)->ExceptionCheck(env)) {
        if (mode == 2) result = im_mobile_tcp_send_preferred(buffer, (size_t)len);
        else if (mode == 1) result = im_mobile_tcp_send_next(buffer, (size_t)len);
        else result = im_mobile_tcp_send_on((int64_t)id, buffer, (size_t)len);
    }
    clear_bytes(buffer, sizeof(buffer));
    return result;
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_tcpSendOn(
        JNIEnv *env, jclass type, jlong id, jbyteArray data) {
    (void)type;
    return (jint)tcp_send_path(env, id, data, 0);
}

JNIEXPORT jlong JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_tcpSendNext(
        JNIEnv *env, jclass type, jbyteArray data) {
    (void)type;
    return tcp_send_path(env, 0, data, 1);
}

JNIEXPORT jlong JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_tcpSendPreferred(
        JNIEnv *env, jclass type, jbyteArray data) {
    (void)type;
    return tcp_send_path(env, 0, data, 2);
}

JNIEXPORT jint JNICALL Java_com_kutlusoy_indiemesh_NativeBridge_tcpReceiveOn(
        JNIEnv *env, jclass type, jlong id, jbyteArray data) {
    (void)type;
    if (!exact(env, data, IM_MESSAGE_MAX)) return -1;
    uint8_t buffer[IM_MESSAGE_MAX] = {0};
    jint result = im_mobile_tcp_receive_on((int64_t)id, buffer, sizeof(buffer));
    (*env)->SetByteArrayRegion(env, data, 0, IM_MESSAGE_MAX, (jbyte *)buffer);
    clear_bytes(buffer, sizeof(buffer));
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
