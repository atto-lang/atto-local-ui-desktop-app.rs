# Atto process registry, candidate v1

Goal: find logical Atto apps even when executable names are java, node, dotnet, or a native host. User-owned local scope only. Producers append lifecycle events to their own JSONL segment; daemon is the sole SQLite writer. Registry update and raw event and offset commit together. Raw rejected/stale records remain diagnostic evidence; no direct producer writes to SQLite.

Example lifecycle event (illustrative identity values, not usable as real identity):

    {"v":1,"instance":"random-process-incarnation","pid":123,"seq":1,"timestamp_ms":100,"kind":"lifecycle","data":{"phase":"start","identity":{"boot_id":"host-boot-id","pid_namespace":"pid:[12345]","start_ticks":456},"app":"billing-service","backend":"java"}}

Phases: start, heartbeat, exit. Data repeats immutable identity and logical labels. Strictly increasing unsigned sequence within instance. Exit report is terminal as a producer claim. Actual OS observation is separate; stale/duplicate/conflicting events cannot revive it. Registry claims are not authenticated process ownership. No command line, environment, credentials, source code or process arguments collected. Name/workspace/artifact and parent identity enrichment must be explicitly minimized.

Linux pilot: read /proc stat and verify boot ID, daemon PID namespace and start ticks; no PID-only matching. Missing is confirmed only by OS absence observation; access failure/foreign namespace remains unknown. Distinguish zombie, reported exit still present, disappeared without exit, confirmed exit and unknown. A disappearance does not prove crash or exit code. A zombie has already terminated and must be reaped by its parent. OS reads are point-in-time, not atomic proof of identity or authority to signal. macOS/Windows return unknown pending native birth-identity and handle adapters. Container namespace translation is unsupported.

Optional Unix producer-only IPC wake endpoint implemented as a candidate: ATTO_LOCALD_PRODUCER_SOCKET (or --producer-socket), distinct ATTO_LOCALD_PRODUCER_TOKEN. Producer first appends complete event to log, then connects and sends 32 capability bytes plus one phase byte (1 start, 2 heartbeat, 3 exit). Daemon validates same-user peer and capability, schedules a coalesced spool poll, and returns HINT newline (not a durable acknowledgement). Hint carries no PID, path, commands, or claims; only committed log changes registry. Bounded admission and timeouts; periodic polling remains mandatory even without hints. Producer endpoint disabled by default and refused on Windows until platform identity/ACL qualification. No TCP fallback. Subscriber token cannot submit hints and producer token cannot subscribe. Actual registration authentication, durable acknowledgement, producer clients across backends, live IPC tests and snapshot UI remain open.

Stop/restart controls are intentionally absent. Require explicit user selection, verified user ownership, immutable OS process handle or pidfd, fresh identity and graceful stop escalation; don't kill by PID from log or by executable name. Do not auto-kill zombies or silent processes. Parent wait/reap is a separate owner responsibility.

Backend contract: Java/JVM, Node/Wasm, Rust, LLVM, .NET, Forge emit logical instance identity from a host-side adapter or launcher; no per-event guest I/O or guest runtime GC dependency. Producer wiring and cross-backend execution are not implemented in this PR. macOS birth timestamp and Windows process creation time/handle need independent profiles, not Linux ticks.

Tests: typed admission, terminal sequence, PID reuse status, Linux proc parsing and current-process observation. Exact-head compile/run, real crash/reap fixtures, IPC authorization, SQLite fault injection, retention, process snapshot UI and platform parity are open.

Finite reference lifecycle model in tests/lifecycle_model.rs: 60 reachable abstract states with lost/coalesced hints, duplicate/replay, atomic claim publication and independent observations. Not a proof of real OS or SQLite behavior.
