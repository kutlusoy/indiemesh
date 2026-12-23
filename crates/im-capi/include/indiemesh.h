/* IndieMesh C ABI, version 1 (IM-Applications: interface).
 *
 * All functions return 0 or a positive count on success and a negative
 * IM_ERR_* code on failure. A node handle is owned by the caller and is freed
 * with im_node_free. Calls on one handle are serialized internally, so a
 * handle may be used from several threads, but a blocking call (connect,
 * poll) holds it. im_node_free must not run while another call uses the
 * handle. Strings are NUL terminated UTF-8. Buffers are caller owned
 * and always come with a length. The library keeps no callbacks.
 */
#ifndef INDIEMESH_H
#define INDIEMESH_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define IM_ABI_VERSION 1u
#define IM_SEED_LEN 32
#define IM_PEER_ID_LEN 38
#define IM_SERVICE_LEN 16

#define IM_OK 0
#define IM_ERR_ARGUMENT (-1)
#define IM_ERR_WOULD_BLOCK (-2)
#define IM_ERR_NO_PEER (-3)
#define IM_ERR_NO_CHANNEL (-4)
#define IM_ERR_CLOSED (-5)
#define IM_ERR_IO (-6)
#define IM_ERR_LIMIT (-7)
#define IM_ERR_STATE (-8)
#define IM_ERR_TOO_LARGE (-9)
#define IM_ERR_PANIC (-10)

#define IM_MODE_MESSAGE 0
#define IM_MODE_STREAM 1

#define IM_EVENT_INCOMING 1
#define IM_EVENT_ACCEPTED 2
#define IM_EVENT_REJECTED 3
#define IM_EVENT_READABLE 4
#define IM_EVENT_WRITABLE 5
#define IM_EVENT_REMOTE_FINISHED 6
#define IM_EVENT_RESET 7
#define IM_EVENT_DATAGRAM 8
#define IM_EVENT_PEER_CLOSED 9
#define IM_EVENT_CONNECTED 10
/* Routed datagram: service holds the 16 octet source destination (not
 * authenticated), the payload is read with im_node_datagram_read. */
#define IM_EVENT_ROUTED 11
/* connect_routed gave up: service holds the destination. */
#define IM_EVENT_ROUTED_FAILED 12
/* Message on a subscribed topic (IM-Applications: programs): service holds the 16 octet topic
 * id, peer the authentic publisher, the payload is read with
 * im_node_datagram_read. */
#define IM_EVENT_TOPIC 13

#define IM_ROUTE_FORWARD 1u
#define IM_ROUTE_GATEWAY 2u
#define IM_DEST_LEN 16

#define IM_CAP_MESSAGE 1u
#define IM_CAP_RELAY 2u
#define IM_CAP_GATEWAY 4u
#define IM_CAP_INTRODUCE 8u

#define IM_BACKUP_CODE_LEN 64
#define IM_BACKUP_FILE_LEN 91
#define IM_BACKUP_SHARE_LEN 64

typedef struct ImNode ImNode;

typedef struct ImEvent {
    uint32_t kind;
    /* Channel handle, 0 when the event has none. */
    uint64_t channel;
    /* Peer of the event, all zero when it has none. */
    uint8_t peer[IM_PEER_ID_LEN];
    uint8_t service[IM_SERVICE_LEN];
    uint32_t mode;    /* IM_MODE_* for INCOMING */
    uint32_t reason;  /* 1 no service, 2 busy, 3 refused for REJECTED */
    uint32_t data_len; /* bytes waiting for im_node_datagram_read */
} ImEvent;

uint32_t im_abi_version(void);
/* The library version, for example "0.1.0". Static string, never freed. */
const char *im_version(void);

/* Creates a node from a 32 octet identity seed. */
int32_t im_node_new(const uint8_t *seed, size_t seed_len, ImNode **out);
void im_node_free(ImNode *node);
int32_t im_node_peer_id(const ImNode *node, uint8_t *out, size_t len);

/* Links. Addresses are "host:port". connect_* block up to timeout_ms. */
int32_t im_node_connect_tcp(ImNode *node, const char *address, uint32_t timeout_ms);
int32_t im_node_connect_udp(ImNode *node, const char *address, uint32_t timeout_ms);
/* Serves any number of UDP initiators on one socket; writes the bound port. */
int32_t im_node_serve_udp(ImNode *node, const char *bind_address, uint32_t max_sessions,
                          uint16_t *port_out);
/* Accepts one TCP initiator on bind_address, waiting up to timeout_ms. */
int32_t im_node_accept_tcp(ImNode *node, const char *bind_address, uint32_t timeout_ms,
                           uint16_t *port_out);

int32_t im_node_listen(ImNode *node, const char *service);

/* Events. Returns the number written. Datagram payloads are read with
 * im_node_datagram_read, oldest first. */
int32_t im_node_poll(ImNode *node, uint32_t timeout_ms, ImEvent *events, size_t capacity);
int32_t im_node_datagram_read(ImNode *node, uint8_t *out, size_t len);

/* Channels. Handles are never reused within one node. */
int32_t im_channel_open(ImNode *node, const uint8_t *peer, const char *service, uint32_t mode,
                        uint64_t *out);
int32_t im_channel_accept(ImNode *node, uint64_t channel);
int32_t im_channel_reject(ImNode *node, uint64_t channel, uint32_t reason);
/* Returns bytes taken (stream) or the message length (message), or an error. */
int64_t im_channel_send(ImNode *node, uint64_t channel, const uint8_t *data, size_t len);
int64_t im_channel_receive(ImNode *node, uint64_t channel, uint8_t *out, size_t len);
int32_t im_channel_finish(ImNode *node, uint64_t channel);
int32_t im_channel_reset(ImNode *node, uint64_t channel);

int32_t im_send_datagram(ImNode *node, const uint8_t *peer, const char *service,
                         const uint8_t *data, size_t len);
int32_t im_peer_close(ImNode *node, const uint8_t *peer);

/* Routing (IM-Routing: routing). Flags are IM_ROUTE_*: forward traffic for others, and
 * announce the gateway capability. */
int32_t im_node_enable_routing(ImNode *node, uint32_t flags);
int32_t im_node_dest_id(const ImNode *node, uint8_t *out, size_t len);
/* 1 when a route exists, 0 when not. */
int32_t im_node_has_route(const ImNode *node, const uint8_t *dest);
/* Publishes the services this node offers (IM-Applications: programs): names, one per line, at
 * most four; an empty string withdraws them. Only hashes go on the mesh. */
int32_t im_node_offer_services(ImNode *node, const char *names);
/* Topics: names, one per line, at most 16; replaces the earlier list. */
int32_t im_node_subscribe(ImNode *node, const char *names);
/* Signed message of at most 40 octets to the neighbours. */
int32_t im_node_publish(ImNode *node, const char *topic, const uint8_t *data, size_t len);
/* Reachable providers of a service, nearest first, as 19 octet records: the
 * 16 octet destination, the relays on the way (1 octet) and the route metric
 * (2 octets, big endian). Returns how many were written. */
int32_t im_node_providers(const ImNode *node, const char *service, uint8_t *out, size_t out_len);
/* The result arrives as IM_EVENT_CONNECTED or IM_EVENT_ROUTED_FAILED. */
int32_t im_node_connect_routed(ImNode *node, const uint8_t *dest);
int32_t im_node_accept_routed(ImNode *node);
int32_t im_node_send_routed(ImNode *node, const uint8_t *dest, const uint8_t *data, size_t len);

/* Offers the node as an application gateway with the default policy (ports
 * 80 and 443, no private destinations, any client). Driven by im_node_poll. */
int32_t im_node_gateway_start(ImNode *node);
/* Starts a SOCKS5 proxy on a loopback address; connections go through a
 * gateway the node selects and replaces on failure. Driven by im_node_poll. */
int32_t im_node_socks_start(ImNode *node, const char *bind_address, uint16_t *port_out);

/* Local trust (IM-Architecture: principles): a preference for routing and gateway choice, never
 * a permission to join the network. caps is a mask of IM_CAP_*. */
int32_t im_trust_verify(ImNode *node, const uint8_t *peer, uint32_t caps);
int32_t im_trust_block(ImNode *node, const uint8_t *peer);
/* 1 when an entry was removed, 0 when none existed. */
int32_t im_trust_forget(ImNode *node, const uint8_t *peer);
/* The granted caps mask, 0 for unknown and blocked peers. */
int32_t im_trust_caps(const ImNode *node, const uint8_t *peer);

/* Identity backup (IM-Identity: backup). These functions need no node. Buffers that
 * hold a seed are the caller's to wipe. IM_ERR_CLOSED means a typing error,
 * a wrong password or a damaged file. */
int32_t im_backup_code_encode(const uint8_t *seed, uint8_t *out, size_t len);
int32_t im_backup_code_decode(const uint8_t *text, size_t len, uint8_t *seed_out);
int32_t im_backup_file_export(const uint8_t *seed, const uint8_t *password, size_t password_len,
                              uint8_t *out, size_t len);
int32_t im_backup_file_import(const uint8_t *file, size_t file_len, const uint8_t *password,
                              size_t password_len, uint8_t *seed_out);
/* Share i is written at out + i * IM_BACKUP_SHARE_LEN. Returns count. */
int32_t im_backup_shares_split(const uint8_t *seed, uint32_t threshold, uint32_t count,
                               uint8_t *out, size_t len);
int32_t im_backup_shares_combine(const uint8_t *shares, size_t len, uint8_t *seed_out);

/* Simple mode (IM-Clients: simple mode). The same node with the facade on top: a status for
 * the home screen, contacts with labels, saved state, the backup reminder.
 * im_easy_new turns routing on; pass the bytes of im_easy_save as state, or
 * NULL and 0 for a fresh start. A damaged state gives IM_ERR_ARGUMENT. The
 * node is used with all im_node_* and im_channel_* functions. Addresses are
 * `<address>.indie` or the bare 56 characters, labels UTF-8 of at most 64
 * characters, both as NUL terminated strings on input. */
#define IM_STATUS_NOT_CONNECTED 0
#define IM_STATUS_NEARBY 1
#define IM_STATUS_MESH 2
#define IM_STATUS_MESH_INTERNET 3
#define IM_SETTING_RELAYING 1
#define IM_SETTING_INTERNET_BRIDGE 2
#define IM_SETTING_EXPERT 4
#define IM_CONTACT_BLOCKED 1
#define IM_CONTACT_ONLINE 2
int32_t im_easy_new(const uint8_t *seed, size_t seed_len, const uint8_t *state, size_t state_len,
                    ImNode **out);
int32_t im_easy_status(const ImNode *node);
/* Writes `<address>.indie`, no terminator; returns the length. */
int32_t im_easy_address(const ImNode *node, uint8_t *out, size_t len);
int32_t im_easy_add_contact(ImNode *node, const char *address, const char *label);
int32_t im_easy_block(ImNode *node, const char *address);
/* 1 when something was removed, 0 when not. */
int32_t im_easy_unblock(ImNode *node, const char *address);
int32_t im_easy_remove_contact(ImNode *node, const char *address);
int32_t im_easy_contact_count(const ImNode *node);
/* Contact `index`, sorted by label. address_len and label_len hold the buffer
 * capacities on entry and the lengths on return; IM_ERR_TOO_LARGE means a
 * buffer was too small (the lengths are set). flags: IM_CONTACT_*. */
int32_t im_easy_contact(const ImNode *node, uint32_t index, uint8_t *address, size_t *address_len,
                        uint8_t *label, size_t *label_len, uint32_t *flags);
/* The state to keep next to the identity. out NULL and len 0 returns the size. */
int32_t im_easy_save(const ImNode *node, uint8_t *out, size_t len);
int32_t im_easy_settings(const ImNode *node);
/* Sets the relaying (1), internet bridge (2) and expert (4) bits. */
int32_t im_easy_set_settings(ImNode *node, uint32_t mask);
/* 1 when the backup should be offered now; now_ms is the caller's clock. */
int32_t im_easy_backup_due(const ImNode *node, uint64_t now_ms);
int32_t im_easy_backup_shown(ImNode *node, uint64_t now_ms);
int32_t im_easy_backup_made(ImNode *node);

#ifdef __cplusplus
}
#endif

#endif
