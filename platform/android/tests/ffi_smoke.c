#include <assert.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>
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

    uint8_t out[IM_SIMPLE_ANSWER_MAX];
    assert(im_simple_request((const uint8_t *)"version", 7, out, sizeof(out)) == -2);
    assert(im_simple_tick(1) == -2);
    char dir[64];
    snprintf(dir, sizeof(dir), "/tmp/im-ffi-smoke-%d", (int)getpid());
    assert(im_simple_open(NULL, 1, (const uint8_t *)"en", 2) == -1);
    assert(mkdir(dir, 0700) == 0);
    assert(im_simple_open((const uint8_t *)dir, strlen(dir), (const uint8_t *)"en", 2) == 0);
    int n = im_simple_request((const uint8_t *)"version", 7, out, sizeof(out));
    assert(n > 3 && memcmp(out, "ok\t", 3) == 0);
    n = im_simple_request((const uint8_t *)"home", 4, out, sizeof(out));
    assert(n > 3 && memcmp(out, "ok\nstatus\t", 10) == 0);
    assert(im_simple_request((const uint8_t *)"home", 4, out, 4) == -4);
    assert(im_simple_tick(2) == 0);
    assert(im_simple_close() == 0);
    assert(im_simple_tick(1) == -2);
    return 0;
}
