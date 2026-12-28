#ifndef IM_MOBILE_H
#define IM_MOBILE_H

#include <stddef.h>
#include <stdint.h>

#define IM_SEED_LEN 32
#define IM_PEER_LEN 38

int32_t im_mobile_peer_id(const uint8_t *seed, size_t seed_len,
                          uint8_t *output, size_t output_len);

/* Simple mode (IM-Clients: android): one line commands of IM-Clients: control channel as function calls. */
#define IM_SIMPLE_ANSWER_MAX 16384
int32_t im_simple_set_key(const uint8_t *key, size_t key_len);
int32_t im_simple_open(const uint8_t *dir, size_t dir_len, const uint8_t *locale, size_t locale_len);
int32_t im_simple_request(const uint8_t *line, size_t line_len, uint8_t *output, size_t output_len);
int32_t im_simple_restore(const uint8_t *dir, size_t dir_len, const uint8_t *code, size_t code_len,
                          uint8_t *output, size_t output_len);
int32_t im_qr_decode(const uint8_t *luma, size_t width, size_t height, uint8_t *output, size_t output_len);
int32_t im_simple_tick(uint32_t millis);
int32_t im_simple_close(void);

/* Direct links without a router (IM-Radio: direct links): BLE connections as frame queues, Wi-Fi Aware streams as descriptors. */
int32_t im_ble_open(uint32_t mtu);
int32_t im_ble_push(int32_t id, const uint8_t *frame, size_t len);
int32_t im_ble_pull(int32_t id, uint8_t *output, size_t output_len);
int32_t im_ble_close(int32_t id);
int32_t im_direct_attach(int32_t fd, uint8_t initiator);

#endif
