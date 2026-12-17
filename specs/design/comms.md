# Communications

Antennas, relay mode and its power draw, directed links, occlusion, quantised rate buckets, routing, bandwidth sharing, and what the player can read and control. How rules are written and kept: [`README.md`](README.md). How an antenna's electrical draw sits on the vessel's bus is in [`power.md`](power.md) (POW-18, POW-24, POW-28).

Units: transmit power is watts (W), data rates are bits per second (bps), distances are metres (m), transfers are bytes.

This spec names no part. Each antenna's radio figures and deploy animation are in its part definition (`specs/part-data.md`); the rules here say what those figures mean. Examples use hypothetical parts.

## 1. The network

**COMM-1.** The communications network connects *endpoints*: ground stations and vessels carrying at least one antenna. One ground station is designated *home* (the space centre on the home body). Ground stations are always powered and can originate, receive and relay.

**COMM-2.** Each antenna has four radio figures in its definition: transmit power in watts, gain (dimensionless), maximum data rate in bits per second, and reference distance in metres (the separation at which two identical antennas of that kind reach their maximum rate). A deployable antenna also names its deploy animation and whether it can retract once extended.

**COMM-3.** A deployable antenna starts every launch folded and neither transmits, receives nor relays until fully extended. In flight the player extends it, and retracts it if its definition says it retracts; each takes the length of its animation, a retracting antenna stops once folded, and a moving antenna takes no command until the move ends (as for deployable solar panels, POW-12). Non-deployable and internal antennas are always deployed.

## 2. Relay mode and power

**COMM-4.** Every antenna — external and internal alike — has a *relay mode*, off by default at launch, switchable in flight and in the editor.

**COMM-5.** While an antenna's relay mode is on (and the antenna is deployed and untripped), it draws its full transmit power continuously from its vessel's electrical bus, and the vessel may relay traffic for other vessels through it.

**COMM-6.** While an antenna's relay mode is off, it never relays. Receiving costs no power. Originating outgoing traffic for its own vessel draws the antenna's full transmit power from its vessel's bus while traffic is actively flowing over that antenna — independent of the allocated data rate — and nothing while idle or with no route. An antenna in relay mode that also originates traffic draws its transmit power once, not twice.

**COMM-7.** An antenna's electrical draw is a consumer in the third class (POW-18). An antenna does not derate when power is short: if it receives less than its full draw, it *trips* — dropping offline (neither relaying nor originating) and drawing nothing so the vessel's batteries can recover. Once the bus recovers, it resets automatically and comes back online.
Open: the exact recovery condition and hysteresis threshold (for example, battery charge rising above a recovery level, or generation alone covering the load).

**COMM-8.** Communications draws power only locally on each vessel's own bus and never couples vessels into one resource group (`architecture.md` D25). A vessel's relay or originating state reaches the network only as discrete online and offline transitions.

## 3. Links, occlusion and rate buckets

**COMM-9.** A directed link from endpoint A to endpoint B exists when A has at least one deployed, untripped antenna eligible to transmit on that hop and B has at least one deployed antenna to receive. On an originating hop (A is the flow's source) any deployed, untripped antenna on A is eligible to transmit; on a relay hop (A is an intermediate vessel forwarding another vessel's traffic) only deployed, untripped antennas on A with relay mode on are eligible to transmit. Ground stations may transmit and relay on all of their antennas. A vessel with no active relay-mode antenna is therefore an endpoint only (originating or receiving), never a relay.

**COMM-10.** For a transmitting antenna `tx` on A and a receiving antenna `rx` on B at separation `r`, signal-to-noise ratio is `tx_power_tx × gain_tx × gain_rx ÷ (r² × N₀)` and the transmitting antenna's reference SNR is `tx_power_tx × gain_tx² ÷ (ref_distance_tx² × N₀)` (with noise floor `N₀ = 1`). The continuous rate of the pair is `min(max_rate_tx, max_rate_rx) × min(1, ln(1 + SNR) ÷ ln(1 + SNR_ref))`. A directed link uses the eligible `(tx, rx)` pair that maximises achievable rate. Two identical 100 W, 5,000 bps antennas at their reference distance achieve 5,000 bps; closer than that they stay capped at 5,000 bps.

**COMM-11.** A link is *occluded* — and its rate is zero — when any celestial body in the pair's occluder set intersects the line segment between the two endpoints. The occluder set is the lowest common ancestor of the two endpoints' primary bodies in the SOI tree, together with the subtrees of the two bodies directly beneath it (where distinct from the ancestor).
Open: terrain occlusion for endpoints on the ground (as in POW-66).

**COMM-12.** Each unblocked link's continuous rate is quantised into ten equal-width buckets of the link's hardware ceiling (the largest `min(max_rate_tx, max_rate_rx)` over the pair's eligible antennas), reported at the bucket floor, and at the full ceiling above the knee. Link rates therefore remain piecewise constant between discrete bucket-crossing and occlusion events.

## 4. Jobs, routing and bandwidth sharing

**COMM-13.** Traffic consists of *jobs*:
- a *packet*: a one-shot transfer of a fixed number of bytes from one endpoint to another, which completes when all bytes are delivered;
- *broadcast* and *receive* streams matched by topic: a broadcast supplies up to its target rate, divided among matching receivers, each capped by its own maximum rate.

**COMM-14.** Each active flow follows the directed path from source to destination that maximises the path's bottleneck (minimum) link rate, passing only through ground stations and vessels with an active, untripped relay-mode antenna as intermediate hops.

**COMM-15.** Active flows sharing links divide link capacity by lexicographic max-min fairness (water-filling), bounded by each link's quantised rate, each flow's ceiling, and (for broadcasts) the broadcast's target rate.

**COMM-19.** Stored commands ([`command.md`](command.md)) are broadcast on one topic, from home and from each vessel whose Remote Consoles generate more than its own store takes (CMD-9). A vessel broadcasts from itself as an endpoint: it reaches only what its antennas reach. A store receives on that topic from every broadcaster together.

## 5. What there is to know, and what the player controls

**COMM-16.** In flight, each vessel has its path-to-home summary (whether a path exists, bottleneck rate, slowest hop, direct SNR and direct rate) and, per antenna, its deploy state, relay mode, power or tripped state, and current electrical draw.

**COMM-17.** In flight the player can extend or retract each deployable antenna (retractable ones only, COMM-3) and switch relay mode on or off for each antenna (COMM-4).

**COMM-18.** In the editor, each antenna's radio figures (transmit power, gain, maximum rate, reference distance) are readable before it is placed. The player can switch relay mode on or off per antenna (setting its launch state and counting its draw in the editor's power budget, POW-28) and pose deployable antennas extended or folded (launching folded, as for solar panels, POW-69).
Open: is a retracted antenna's reach hidden until it is deployed?
