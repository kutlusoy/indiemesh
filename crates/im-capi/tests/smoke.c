/* Smoke test of the C ABI: two nodes in one process exchange an echo over a
 * reliable UDP link. Built and run by CI and by tests/c_abi.rs. */
#include <pthread.h>
#include <stdio.h>
#include <string.h>

#include "../include/indiemesh.h"

#define CHECK(cond)                                                          \
    do {                                                                     \
        if (!(cond)) {                                                       \
            fprintf(stderr, "%s:%d: %s\n", __FILE__, __LINE__, #cond);      \
            return 1;                                                        \
        }                                                                    \
    } while (0)

_Static_assert(sizeof(ImEvent) == 88, "ImEvent layout");

static ImNode *server;
static volatile int stop;

static void *serve(void *unused) {
    (void)unused;
    uint8_t buffer[256];
    ImEvent events[8];
    while (!stop) {
        int32_t n = im_node_poll(server, 10, events, 8);
        for (int32_t i = 0; i < n; i++) {
            if (events[i].kind == IM_EVENT_INCOMING) {
                im_channel_accept(server, events[i].channel);
            } else if (events[i].kind == IM_EVENT_READABLE) {
                int64_t got = im_channel_receive(server, events[i].channel, buffer, sizeof buffer);
                if (got > 0) {
                    im_channel_send(server, events[i].channel, buffer, (size_t)got);
                }
            }
        }
    }
    return NULL;
}

int main(void) {
    CHECK(im_abi_version() == IM_ABI_VERSION);

    uint8_t seed_a[IM_SEED_LEN], seed_b[IM_SEED_LEN];
    memset(seed_a, 1, sizeof seed_a);
    memset(seed_b, 2, sizeof seed_b);
    ImNode *client = NULL;
    CHECK(im_node_new(seed_a, sizeof seed_a, &server) == IM_OK);
    CHECK(im_node_new(seed_b, sizeof seed_b, &client) == IM_OK);
    CHECK(im_node_new(seed_a, 5, &client) == IM_ERR_ARGUMENT);
    CHECK(im_node_listen(NULL, "x") == IM_ERR_ARGUMENT);

    uint8_t server_id[IM_PEER_ID_LEN];
    CHECK(im_node_peer_id(server, server_id, sizeof server_id) == IM_PEER_ID_LEN);
    CHECK(im_node_listen(server, "echo") == IM_OK);
    uint16_t port = 0;
    CHECK(im_node_serve_udp(server, "127.0.0.1:0", 8, &port) == IM_OK);
    CHECK(port != 0);

    pthread_t thread;
    CHECK(pthread_create(&thread, NULL, serve, NULL) == 0);

    char address[64];
    snprintf(address, sizeof address, "127.0.0.1:%u", port);
    CHECK(im_node_connect_udp(client, address, 3000) == IM_OK);

    uint64_t channel = 0;
    CHECK(im_channel_open(client, server_id, "echo", IM_MODE_STREAM, &channel) == IM_OK);
    CHECK(channel != 0);

    const char *message = "hello through the C ABI";
    size_t length = strlen(message);
    int64_t sent = -1;
    ImEvent events[8];
    uint8_t reply[128];
    size_t have = 0;
    for (int round = 0; round < 500 && have < length; round++) {
        im_node_poll(client, 10, events, 8);
        if (sent < (int64_t)length) {
            int64_t n = im_channel_send(client, channel, (const uint8_t *)message + (sent < 0 ? 0 : sent),
                                        length - (size_t)(sent < 0 ? 0 : sent));
            if (n > 0) sent = (sent < 0 ? 0 : sent) + n;
        }
        int64_t got = im_channel_receive(client, channel, reply + have, sizeof reply - have);
        if (got > 0) have += (size_t)got;
    }
    CHECK(have == length);
    CHECK(memcmp(reply, message, length) == 0);

    CHECK(im_channel_receive(client, channel + 1000, reply, sizeof reply) == IM_ERR_NO_CHANNEL);
    CHECK(im_channel_reset(client, channel) == IM_OK);
    CHECK(im_channel_send(client, channel, (const uint8_t *)"x", 1) == IM_ERR_NO_CHANNEL);

    stop = 1;
    pthread_join(thread, NULL);
    im_node_free(client);
    im_node_free(server);
    puts("c abi ok");
    return 0;
}
