# Reconnect fault injection and bounded reference

The actual listener is tested against a private same-user UDS fixture, independently of the daemon implementation. Assertions cover exact 64-byte handshake, EOF before welcome (fatal), a gap after a committed event (fatal, no cursor advance), and loss midway through a frame (discard partial bytes, reconnect with the committed cursor, accept next whole event). No mock SQLite or mock listener. Does not qualify a hostile same-user peer as trusted.

The bounded reference explores two retries and two committed rows, with 172 reachable states and 252 transitions. Five mutants rejected: stale resume cursor, retained partial bytes, refreshed retry budget, pre-welcome retry, and protocol-error retry. Abstract states, not a proof of arbitrary retry counts, timing, actual Rust or liveness. Actual compiled test execution pending.
