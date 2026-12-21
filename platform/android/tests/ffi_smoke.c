#include <assert.h>
#include <string.h>
#include "../app/src/main/cpp/im_mobile.h"

int main(void) {
    const uint8_t seed[IM_SEED_LEN] = {
        0x9d,0x61,0xb1,0x9d,0xef,0xfd,0x5a,0x60,0xba,0x84,0x4a,0xf4,0x92,0xec,0x2c,0xc4,
        0x44,0x49,0xc5,0x69,0x7b,0x32,0x69,0x19,0x70,0x3b,0xac,0x03,0x1c,0xae,0x7f,0x60
    };
    const uint8_t expected[IM_PEER_LEN] = {
        0x00,0x24,0x08,0x01,0x12,0x20,
        0xd7,0x5a,0x98,0x01,0x82,0xb1,0x0a,0xb7,0xd5,0x4b,0xfe,0xd3,0xc9,0x64,0x07,0x3a,
        0x0e,0xe1,0x72,0xf3,0xda,0xa6,0x23,0x25,0xaf,0x02,0x1a,0x68,0xf7,0x07,0x51,0x1a
    };
    uint8_t id[IM_PEER_LEN] = {0};
    assert(im_mobile_peer_id(seed, sizeof(seed), id, sizeof(id)) == 0);
    assert(memcmp(id, expected, sizeof(id)) == 0);
    assert(im_mobile_peer_id(seed, 31, id, sizeof(id)) == -1);
    assert(im_mobile_peer_id(NULL, sizeof(seed), id, sizeof(id)) == -1);
    assert(im_mobile_peer_id(seed, sizeof(seed), id, 37) == -1);
    uint8_t out[IM_MESSAGE_MAX];
    uint8_t addr[4] = {127,0,0,1};
    uint8_t message[1] = {42};
    memset(out, 0xff, sizeof(out));
    assert(im_mobile_exchange(seed, sizeof(seed), id, sizeof(id), addr, addr,
                              32001, 32002, 0, message, sizeof(message), out, sizeof(out)) == -1);
    for (size_t i = 0; i < sizeof(out); i++) assert(out[i] == 0);
    assert(im_mobile_exchange(seed, sizeof(seed), id, sizeof(id), addr, addr,
                              32001, 32002, 2, message, sizeof(message), out, sizeof(out)) == -1);
    assert(im_mobile_service_state() == 0);
    memset(out, 0xff, sizeof(out));
    assert(im_mobile_service_exchange(seed, sizeof(seed), id, sizeof(id), addr, addr,
                                      32001, 32002, 0, message, sizeof(message), out, sizeof(out)) == -8);
    for (size_t i = 0; i < sizeof(out); i++) assert(out[i] == 0);
    assert(im_mobile_service_command(0) == 1);
    assert(im_mobile_service_policy_reason() == 1);
    assert(im_mobile_service_exchange(seed, sizeof(seed), id, sizeof(id), addr, addr,
                                      32001, 32002, 0, message, sizeof(message), out, sizeof(out)) == -9);
    assert(im_mobile_service_observe(80, 0, 1, 2) == 0);
    assert(im_mobile_service_exchange(seed, sizeof(seed), id, sizeof(id), addr, addr,
                                      32001, 32002, 0, message, sizeof(message), out, sizeof(out)) == -1);
    assert(im_mobile_service_command(1) == 3);
    assert(im_mobile_service_exchange(seed, sizeof(seed), id, sizeof(id), addr, addr,
                                      32001, 32002, 0, message, sizeof(message), out, sizeof(out)) == -8);
    assert(im_mobile_service_command(2) == 1);
    assert(im_mobile_service_command(3) == 0);
    assert(im_mobile_service_state() == 0);
    int64_t paths[IM_TCP_PATH_MAX] = {0};
    assert(im_mobile_tcp_paths(paths, IM_TCP_PATH_MAX) == 0);
    for (size_t i = 0; i < IM_TCP_PATH_MAX; i++) assert(paths[i] == -1);
    assert(im_mobile_tcp_paths(paths, IM_TCP_PATH_MAX - 1) == -1);
    int64_t quality[IM_TCP_QUALITY_LEN] = {0};
    assert(im_mobile_tcp_quality(quality, IM_TCP_QUALITY_LEN) == 0);
    for (size_t i = 0; i < IM_TCP_QUALITY_LEN; i++) assert(quality[i] == -1);
    assert(im_mobile_tcp_quality(quality, IM_TCP_QUALITY_LEN - 1) == -1);
    assert(im_mobile_tcp_quality(NULL, IM_TCP_QUALITY_LEN) == -1);
    assert(im_mobile_tcp_attach_owned(-1, seed, sizeof(seed), expected, sizeof(expected), 0) == -1);
    assert(im_mobile_tcp_close_path(-1) == -1);
    assert(im_mobile_tcp_close_path(0) == -10);
    assert(im_mobile_tcp_send_on(-1, message, sizeof(message)) == -1);
    assert(im_mobile_tcp_send_on(0, message, sizeof(message)) == -8);
    assert(im_mobile_tcp_send_next(message, sizeof(message)) == -8);
    assert(im_mobile_tcp_send_preferred(message, sizeof(message)) == -8);
    assert(im_mobile_tcp_send_preferred(message, 0) == -1);
    memset(out, 0xff, sizeof(out));
    assert(im_mobile_tcp_receive_on(-1, out, sizeof(out)) == -1);
    for (size_t i = 0; i < sizeof(out); i++) assert(out[i] == 0);
    memset(out, 0xff, sizeof(out));
    assert(im_mobile_tcp_receive_on(0, out, sizeof(out)) == -8);
    for (size_t i = 0; i < sizeof(out); i++) assert(out[i] == 0);
    return 0;
}
