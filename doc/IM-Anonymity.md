# Anonymity

What the network hides today, what it cannot hide, and the planned cell layer. Design only for the cell layer; nothing of it is built.

Contents: [1 Position](#1-position); [2 Adversaries](#2-adversaries); [3 What holds today](#3-what-holds-today); [4 Cell layer](#4-cell-layer); [5 Not promised](#5-not-promised).

## 1. Position

The base network is authenticated and pseudonymous, not anonymous. Relays see the source and destination identifiers of every data frame and the volume; the open handshake shows each peer the other's identity; a gateway sees who exits to where. The goal is anonymity by default where it can be enforced. Anonymity is not a switch but a statement about an adversary, so the interface says which adversaries a connection resists and never calls it "complete".

The suffix `.anon` is reserved for addresses that run over the cell layer. It stays unused until the layer exists and has been reviewed.

## 2. Adversaries

| Adversary | Sees today | Hidden by default? |
| --- | --- | --- |
| Anybody outside the mesh | nothing of the interior; a gateway sees its clients | yes for the interior; a gateway client is visible to its gateway |
| A relay | routing ids of source and destination, sizes, timing | only with the cell layer |
| A neighbour | the IP or radio id of the shared link | no: that is the price of a direct link |
| A service provider | the identity of a client | yes, if the client uses a fresh identity per purpose (possible today) |
| A client | the identity of the provider, since the address is the key | no, by design |
| A person with a radio receiver | that a transmitter is there, timing, volume, direction | never: radio cannot hide that it radiates |
| Somebody watching the whole mesh | everything, by timing correlation | never promised |

What can be enforced is one property: **no relay learns both ends**.

## 3. What holds today

- No account, registry or name ties an address to a person; anybody makes a fresh key in a moment.
- A service is found by its key, never by an IP address; the application layer carries no network address.
- Application identities are separate from the node identity ([IM-Applications](IM-Applications.md#1-interface-and-addresses)).
- Sealed mailbox messages hide their content from the mailbox.
- Gateways are chosen by the client and by local preference, not from a central list.

This is pseudonymity and must be called that.

## 4. Cell layer

A relay sees source and destination because it must forward by destination. Hiding the pair needs layered encryption over a path of at least two relays the sender chooses. The lean form:

- **One mechanism, one frame kind** (kind 6, fixed size cell). The sender picks `k` relays (default 2 or 3) from its routing table, wraps the payload in `k` layers keyed to those relays' identities (the X25519 form of the identity, as for sealed messages) and sends the cell to the first relay. Each relay removes one layer and learns only the next hop. The last relay delivers to the destination as a normal routed frame or to a local service.
- **Meeting without a directory.** A provider that wants to hide its position publishes, in its service record (frame 4), the routing id of a rendezvous relay that forwards cells to it, instead of its own. A client sends a cell to that relay. This reuses what exists; the weakness is that the chosen relay knows the provider, so a provider picks several and changes them.
- **Cell size** equals the smallest path MTU of the mesh profile. On radio the cell is about 180 octets and a three relay path costs up to nine hops, so the layer is off on radio hops by default; a path that would cross a radio hop is sent plainly and the interface says so.
- **No cover traffic** at first, so the layer resists one relay and a minority of colluding relays, not an observer of several links. The interface says so.
- **A small mesh has no anonymity:** with fewer than about ten forwarding relays a path is attributable by exclusion. The interface shows "protected" only when enough relays are known.
- **Policy.** Cells on by default across IP links when enough relays are known, plain routing otherwise with the state visible. Mailbox and topics are not layered in the first version.
- **Gateways.** A client may reach a gateway through a cell path so the gateway sees the exit, not the client. Per-client quotas then become per-path, which conflicts with abuse limits and needs a decision.

**Costs.** One new frame kind (so before the wire freeze or never), path choice in the router, a key per layer, padding, latency per hop, relays carrying strangers' traffic under the same fairness limits as everywhere ([IM-Routing](IM-Routing.md#1-decision-and-model)). A homemade anonymity protocol is not trusted without outside review; the cell construction and the sealed messages should be reviewed together.

**Open before any code.** How a sender finds enough relays without a directory (an attacker flooding the table with identities biases selection; mitigations are a minimum age of announcements, per-neighbour table limits that exist, and preferring relays the user trusts), the cell size for small-MTU radios, whether the layer ships without cover traffic, the gateway abuse model, and the review.

## 5. Not promised

No protection against a global observer, against compromise of an endpoint, against a majority of relays, or for a node that has only one neighbour. No guarantee that `.anon` means anything until the layer exists and has been reviewed.
