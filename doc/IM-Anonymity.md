# Anonymity

What anonymity the network gives today and the planned cell layer.

Contents: [Anonymity Layer (design sketch)](#anonymity-layer-design-sketch)


## Anonymity Layer (design sketch)




### 1. Purpose and status

The base network provides authenticated, pseudonymous communication, not anonymity ([Address Format](IM-Identity.md#address-format) section 5). Relays see the source and destination identifiers of every data frame and the volume of traffic; the open handshake shows each peer the other's identity. A gateway sees who exits to where ([Application gateway](IM-Applications.md#application-gateway)).

Some uses need more: a service whose location must not be learned, a client that must not be linked to its address, communication where a relay must not learn both ends. The suffix `.anon` is reserved for addresses that run over such a layer. This document states the threat model, what could be built on the existing parts and what is not promised. It is a plan to decide on, not a specification.

### 2. Principles

1. The layer is optional and opt-in. The base network and `.indie` addresses are unchanged and never claim anonymity.
2. It stays open and permissionless ([Open Network Principles](IM-Architecture.md#open-network-principles)). Anybody may relay, nobody needs a certificate, a directory authority or a vote. A design that needs a trusted directory is rejected.
3. An honest statement of limits belongs with the feature. A user interface MUST NOT call a connection anonymous unless it runs over this layer, and MUST describe the adversaries it does not resist.
4. Anonymity costs latency and bandwidth. Constrained radio links may not be able to carry it; the layer is a profile, not a requirement of the network.

### 3. Threat model

Adversaries considered:

| Adversary | Sees | Goal |
| --- | --- | --- |
| A relay | frames that cross it | learn who talks to whom |
| A colluding fraction of relays | everything its members see | link sender and receiver |
| The gateway operator | the exit destination and the client identity | link a client to its internet activity |
| The destination | the identity or address of the peer | learn the origin of a request |
| A local passive observer of one link | sizes and timing on that link | confirm a suspicion |

Not resisted, in the first version: a global passive adversary that observes the whole mesh and correlates timing and volume (end to end confirmation); an adversary that controls the sender's or the receiver's only neighbour (a node with one link has no choice); traffic analysis on a mesh that is small or silent, where any frame is attributable by exclusion; compromise of an endpoint.

### 4. Building blocks that exist

- Routed end-to-end sessions with their own open handshake ([Routing Design](IM-Routing.md#routing-design) step 6): two ends authenticate through relays that do not hold keys.
- Distinct identities per purpose ([Application Interface](IM-Applications.md#application-interface) section 2): an application identity shares nothing with the node identity.
- Gateways chosen by the client ([Application gateway](IM-Applications.md#application-gateway)) and local preference rather than central lists ([Open Network Principles](IM-Architecture.md#open-network-principles)).

What is missing: layered encryption with several hops chosen by the sender, a way to meet without either side learning the other's location, cover traffic and padding, and a way to find relays without a directory.

### 5. Candidate design

#### 5.1 Circuits

The sender picks `k` relays (default 3) from its routing table, using local trust preference and diversity in the topology, and builds a circuit hop by hop. Each hop is a routed session ([Routing Design](IM-Routing.md#routing-design)) established through the previous hop with the open handshake, so every relay learns only its predecessor and successor. Records are padded to a fixed size. This is the same shape as onion routing; the novelty is only that relays are ordinary mesh nodes and that selection uses the routing table instead of a directory.

Open question: with no directory, a sender only knows nodes it has heard of. An adversary that floods the table with its own identities biases selection. Mitigation candidates: a minimum age of an announcement before it counts, limits per neighbour in the table (already present), and preferring relays the user has chosen to trust.

#### 5.2 Hidden services (`.anon`)

A service publishes introduction points: relays that hold a circuit from the service and accept introduction requests. The `.anon` address is derived from the service key as in [Address Format](IM-Identity.md#address-format). A client builds a circuit to a rendezvous relay of its choice, sends the rendezvous point and a one-time secret through a circuit to an introduction point, and the service builds a circuit to the rendezvous relay. The relay joins the two circuits. Neither side learns the other's location.

The set of introduction points must be findable by an address alone without a central directory. Options: a distributed store keyed by a value blinded from the service key and the current period (so storers cannot enumerate services), kept by the nodes closest to the key in an identifier space; or out-of-band delivery of introduction points inside the address link. The first is the more complex and needs a design for its own abuse and Sybil limits.

#### 5.3 Anonymous gateway use

A client reaches a gateway ([Application gateway](IM-Applications.md#application-gateway)) through a circuit, so the gateway sees the circuit's exit and not the client. The gateway cannot tell users apart, so its per client quotas must become per circuit or per payment token. This conflicts with abuse limits and needs a decision.

### 6. Costs and constraints

- Latency grows with every hop; a three hop circuit over three radio hops is about nine link traversals each way.
- Fixed size cells waste capacity on small packets; the smallest link MTU in the mesh bounds the cell size ([Routing Design](IM-Routing.md#routing-design) path MTU).
- Cover traffic costs battery and airtime. Without it the layer resists only a local observer, which is worth saying plainly to users.
- Relays carry traffic for strangers. The same fairness and quota rules of [Routing Design](IM-Routing.md#routing-design) apply, and a relay operator carries the legal exposure of what passes. Exit traffic exists only at gateways.

### 7. Decisions that are needed before any code

1. The discovery of relays and of introduction points without a directory (section 5.1, 5.2).
2. The cell size and the profile for small MTU radios.
3. Whether the layer ships without cover traffic and says so, or not at all until cover traffic exists.
4. The abuse model for anonymous use of gateways.
5. An independent review of the threat model before the first line of code. A homemade anonymity protocol is not trustworthy without one.

### 8. Not promised

No protection against a global observer, no protection of endpoints, no protection against a majority of relays, no guarantee that the `.anon` suffix means anything until this layer exists and has been reviewed.
