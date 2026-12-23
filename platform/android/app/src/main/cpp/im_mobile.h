#ifndef IM_MOBILE_H
#define IM_MOBILE_H

#include <stddef.h>
#include <stdint.h>

#define IM_SEED_LEN 32
#define IM_PEER_LEN 38
#define IM_MESSAGE_MAX 4096
#define IM_TCP_MESSAGE_MAX 4080
#define IM_TCP_PATH_MAX 4
#define IM_TCP_QUALITY_FIELDS 10
#define IM_TCP_QUALITY_LEN (IM_TCP_PATH_MAX * IM_TCP_QUALITY_FIELDS)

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

/* The caller transfers ownership of a valid connected TCP descriptor. */
int32_t im_mobile_tcp_open_owned(int32_t fd, const uint8_t *seed, size_t seed_len,
                                 const uint8_t *peer, size_t peer_len, uint32_t responder);
int32_t im_mobile_tcp_connected(void);
int32_t im_mobile_tcp_close(void);
int32_t im_mobile_tcp_send(const uint8_t *data, size_t len);
int32_t im_mobile_tcp_receive(uint8_t *output, size_t len);

/* Path IDs are nonnegative; negative return values are errors. */
int64_t im_mobile_tcp_attach_owned(int32_t fd, const uint8_t *seed, size_t seed_len,
                                 const uint8_t *peer, size_t peer_len, uint32_t responder);
int32_t im_mobile_tcp_paths(int64_t *paths, size_t len);
/* Four rows: id, handshake us, sent/received records, sent/received bytes,
 * send/receive errors, idle timeouts, local write us/KiB. -1 marks absence.
 * Pass IM_TCP_QUALITY_LEN values, not bytes. Counters saturate at INT64_MAX. */
int32_t im_mobile_tcp_quality(int64_t *output, size_t len);
int32_t im_mobile_tcp_close_path(int64_t id);
int32_t im_mobile_tcp_send_on(int64_t id, const uint8_t *data, size_t len);
int64_t im_mobile_tcp_send_next(const uint8_t *data, size_t len);
int64_t im_mobile_tcp_send_preferred(const uint8_t *data, size_t len);
int32_t im_mobile_tcp_receive_on(int64_t id, uint8_t *output, size_t len);

/* Simple mode (IM-0049): one line commands of IM-0048 as function calls. */
#define IM_SIMPLE_ANSWER_MAX 16384
int32_t im_simple_open(const uint8_t *dir, size_t dir_len, const uint8_t *locale, size_t locale_len);
int32_t im_simple_request(const uint8_t *line, size_t line_len, uint8_t *output, size_t output_len);
int32_t im_simple_restore(const uint8_t *dir, size_t dir_len, const uint8_t *code, size_t code_len,
                          uint8_t *output, size_t output_len);
int32_t im_simple_tick(uint32_t millis);
int32_t im_simple_close(void);

#endif
