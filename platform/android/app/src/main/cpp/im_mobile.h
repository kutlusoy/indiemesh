#ifndef IM_MOBILE_H
#define IM_MOBILE_H

#include <stddef.h>
#include <stdint.h>

#define IM_SEED_LEN 32
#define IM_PEER_LEN 38
#define IM_MESSAGE_MAX 4096

int32_t im_mobile_peer_id(const uint8_t *seed, size_t seed_len,
                          uint8_t *output, size_t output_len);
int32_t im_mobile_exchange(const uint8_t *seed, size_t seed_len,
                           const uint8_t *peer, size_t peer_len,
                           const uint8_t *local_address, const uint8_t *remote_address,
                           uint16_t local_port, uint16_t remote_port, uint32_t role,
                           const uint8_t *message, size_t message_len,
                           uint8_t *output, size_t output_len);

int32_t im_mobile_service_state(void);
int32_t im_mobile_service_command(uint32_t command);
int32_t im_mobile_service_observe(int32_t battery, int32_t thermal, uint32_t transport, uint32_t flags);
int32_t im_mobile_service_policy_reason(void);
int32_t im_mobile_service_exchange(const uint8_t *seed, size_t seed_len,
                           const uint8_t *peer, size_t peer_len,
                           const uint8_t *local_address, const uint8_t *remote_address,
                           uint16_t local_port, uint16_t remote_port, uint32_t role,
                           const uint8_t *message, size_t message_len,
                           uint8_t *output, size_t output_len);

#endif
