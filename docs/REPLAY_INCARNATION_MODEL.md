# Replay incarnation reference (candidate)

The v0 subscriber cursor has no database-incarnation handshake. This reference explores a proposed v1 rule: an authenticated handshake establishes an incarnation, resets the durable cursor only on a change of incarnation, and each delivery carries the incarnation. The client accepts only the next contiguous row in that incarnation. Duplicate or out-of-order deliveries can be retried; dropping a frame does not advance the cursor.

Run `node tests/models/replay_incarnation.mjs`. Bounds: three incarnations, up to three committed rows in each, and two in-flight frames. The abstract transport can duplicate, reorder, drop and retain old frames across replacement. The client can repeat the handshake. The model checks committed-prefix bounds, incarnation binding, contiguous advancement, same-incarnation monotonicity and no implicit acknowledgment.

Reference execution: 6,793 reachable states; 35,021 transitions; zero baseline violations. Four deliberate mutations rejected: foreign-incarnation acceptance, accepting gaps, resetting a same-incarnation cursor and acknowledging on drop. Census and exact expected failures are asserted.

This is bounded abstract safety, not a proof of the existing Rust daemon, authentication, SQLite persistence, arbitrary cursor size, uniqueness, liveness, real transport scheduling, or actual backend producers. The model represents durable cursor updates as atomic and assumes an authenticated handshake; no authentication implementation is supplied. A real v1 protocol, storage refinement and compiled IPC tests are still required. No v0 wire change in this proposal.
