# Internal security review: routing, gateway, listener and C ABI

- **Date:** 2026-12-22
- **Scope:** `im-route`, the routed handshake and `Node` routing in `im-app`, `gateway`, `socks`, `served`, `UdpListener` reliable mode and pacing in `im-link`, and `im-capi`.
- **Method:** reading of the code against the bounds of [Routing Design](routing.md#routing-design), [Open Network Principles](architecture.md#open-network-principles), [Open Link Handshake Profile](links.md#open-link-handshake-profile), [Reliable transport over datagram links](links.md#reliable-transport-over-datagram-links) and [Application gateway](applications.md#application-gateway), plus the adversarial tests listed below. This is an internal review by the authors of the code. It is not an audit.

## Findings

| # | Area | Finding | Status |
| --- | --- | --- | --- |
| 1 | `im-capi` | `im_node_poll` dropped events that did not fit the caller's buffer. An incoming channel request is not a hint, so it was lost and the channel stayed pending. | Fixed: surplus events stay queued; the queue is bounded (1024) and sheds only readable and writable hints first. Test `events_that_do_not_fit_stay_queued`. |
| 2 | `im-route` | A neighbour could announce a metric below the cost of the link to it, so a lying neighbour looked closer than itself. | Fixed: the metric is raised to the link cost on receipt. Simulator scenarios for lying neighbours. |
| 3 | `im-route` | A black hole neighbour drops traffic silently and the router cannot see it. | Accepted, documented in [Routing Design](routing.md#routing-design) section 6: remedies are local preference, blocking the neighbour and multipath (B4). |
| 4 | Routed handshake | The first handshake message comes from an unauthenticated mesh source. An attacker can fill the 16 pending handshake slots with spoofed sources and delay new routed sessions. Established sessions are not affected. | Accepted, bounded: at most 16 slots, 5 s lifetime per slot, no work beyond one Diffie-Hellman operation per slot. Improved (B6): one neighbour may hold at most 4 of the 16 slots (the router now reports the neighbour a frame arrived from), so a flood through one link cannot starve the others. Spoofing through several links still fills the slots; the bound above holds. Test `one_neighbour_cannot_hold_all_handshake_slots`. |
| 5 | Gateway | The operator's network could be reached by a name that resolves to a private address. | Not present: the address check runs on every resolved address right before connecting. Tests `the_default_policy_refuses_the_operators_own_network`. |
| 6 | Gateway | Identities cost nothing, so per identity limits can be multiplied. | Accepted, documented in [Application gateway](applications.md#application-gateway) section 5: the global limits are the real bound. |
| 7 | SOCKS5 | No authentication, so anything that reaches the listener can use the gateway. | By design: loopback only unless `allow_remote` is set. Documented. |
| 8 | UDP listener | Reliable records could be delivered faster than the application reads. | Not present: at most `max_records_per_poll` records per session and poll leave the transport, the rest closes the window of the sender. |
| 9 | `Node::serve_udp` | The identity could not be shared with the listener. | Not a vulnerability. The listener takes the key as a parameter now, so no second copy of the key exists. |
| 10 | `im-capi` | `im_node_free` while another thread uses the handle is undefined behaviour. | Documented in the header; it cannot be checked at this layer. |
| 11 | CI | The bare-metal job built `im-app`, which cannot build for RISC-V, so the job was red. | Fixed: std crates are excluded. |

## Checked and without finding

- Every decoder of untrusted input (routing frames, application frames, gateway request, SOCKS greeting and request, handshake messages and proof records, Retry) is exercised with random and corrupted input: no panic, bounds hold.
- The verification budget for announcements holds with one and with several flooding neighbours.
- The cookie of the UDP listener does not verify for another address, a distant time or a flipped octet; a Retry is never longer than the first message.
- No panic crosses the C ABI (`catch_unwind` on every entry point); all buffers carry lengths; handles are never reused.

## Not covered

- No coverage guided fuzzing, no sanitizer runs, no review of timing side channels.
- No test on real radio, real NAT or a real mesh; no load test of the gateway.
- The identity key lives in process memory without system keystore protection in the C ABI.
- Cryptographic primitives are those of the dependencies (snow, ed25519-dalek, sha2) and were not reviewed here.
- The conclusion of the earlier review (`security-review-2026-12-21.md`) stands: the software is experimental and MUST NOT be used for real communication before an independent audit.
