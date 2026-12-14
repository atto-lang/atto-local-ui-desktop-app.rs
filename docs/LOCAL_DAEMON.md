# Local workstation and daemon (candidate v0)

Primary native desktop direction: Rust + Qt 6 QML, CXX-Qt bridge; existing Axum/Maud/HTMX retained as optional browser workbench. No WebView or WebSockets for the native UI. Qt build, Rust QObject bindings, model update thread dispatch and deployment are NOT implemented by the QML presentation prototype.

## Executables and transport

atto-locald runs independently of the GUI. It tails one operator-provisioned append-only file or directory of producer JSONL segments, commits rows and per-file offset in a single SQLite transaction, and pushes replay records to connected local clients. The v0 test client is atto-local-listen. Unix/Linux/macOS use filesystem Unix-domain sockets, Windows uses a local named pipe via interprocess. Unix entry points validate the immediate parent directory owner and mode and check kernel peer effective UID in both directions. These checks do not establish executable identity, eliminate ancestor path races or isolate mutually untrusted same-user processes. Windows pipe ACL, peer identity, remote-client refusal verification, stronger server identity and secure discovery are release blockers. Run the prototype only under a trusted user in a private directory with operator-provisioned permissions. A 128-bit random capability supplied through environment authenticates the subscriber; never pass it as a CLI argument or log it. Do not expose the daemon to untrusted users.

Required env: ATTO_LOCALD_LOG (existing regular append-only file or spool directory), ATTO_LOCALD_DB (dedicated telemetry SQLite, never static/runtime index), ATTO_LOCALD_SOCKET (private filesystem path or Windows \\.\pipe\ name), ATTO_LOCALD_TOKEN (32 hex random characters). No shared default secret. Start daemon and listener separately with same settings. ATTO_LOCALD_AFTER defaults to 0; set to last successfully applied event ID on reconnect. Pinned flags2env also accepts --log, --db, --socket and listener --after; the capability is environment-only. Launcher integration is pending.

Optional Unix producer-only wake socket: configure `ATTO_LOCALD_PRODUCER_SOCKET` (or `--producer-socket`) and its distinct environment-only `ATTO_LOCALD_PRODUCER_TOKEN`. This endpoint wakes spool ingestion after an append; it does not accept telemetry payloads, subscriber requests or commands, and its response is not a durable receipt. It is disabled by default and unavailable on Windows pending identity qualification. See [process registry](PROCESS_REGISTRY.md).

Wire v0: client writes 32 token bytes then unsigned 64-bit big-endian cursor. Daemon returns newline-delimited JSON objects {id,record} in ascending database order; heartbeat objects have type=heartbeat and no ID. Client can reconnect with cursor. At-least-once across reconnect; client deduplicates by database incarnation + ID (incarnation handshake is pending). No commands, shell, arbitrary SQL or mutating RPC. Maximum eight subscribers, fixed handshake/write timeouts, 64 rows per batch. Polling prototype, not a hard real-time system.

## Producer contract

Example JSONL (one newline-terminated record per event):

    {"v":1,"instance":"unique-process-boot-id","pid":123,"seq":1,"timestamp_ms":1780000000000,"kind":"process_stats","data":{"rss_bytes":1048576,"cpu_time_ns":1000000}}

Kinds: process_stats, log, error, lifecycle, profiler, debugger, index, coverage. Data fields are provisional, not verified claims. All producer data is untrusted display data. Source adapters must validate exact schema, build identity and units before interpretation. No secrets, environment dumps, raw payloads or credentials in logs. Each log has one serialized writer. A directory may contain up to 128 uniquely named JSONL segments; the daemon polls each in sorted order and processes a bounded batch per file. Rotation creates a new unique filename; do not remove old segments or reuse names. There is no global chronological ordering guarantee. Do not assume concurrent append writes are atomic or durable across filesystems. Partial tail is not consumed; invalid complete records produce rejection receipts; oversized records halt ingestion without advancing offset. No copy-truncate, rename/replace, automatic retention, dedupe by producer ID, or reliable detection of replacement by equal/larger file. Use a fresh log and database together for a new session. Size quotas, rotation with immutable segment identity, loss counters, crash/kill tests and OS service integration are outstanding. Guest instrumentation should enqueue bounded events; host worker handles I/O rather than a per-event guest write.

## Atto tool integration

- AttoIndex: existing typed aql-preview adapter and read-only static.sqlite in SSR branch. Native UI adapter pending; do not duplicate compiler semantic analysis.
- AttoCoverage: existing standalone list-maps/summary/gate and runtime.sqlite; use exact map/static manifest/semantic ID joins. A hit is not proof. Separate snapshots are not atomic.
- AttoDebugger: offline atto-debugger plus experimental atto-debug demo-target/attach; no current compiler probe support claimed. Explicitly enrolled diagnostic targets only, read-only offline capture initially; never implicit attach or arbitrary eval.
- AttoProfiler: Rust reference recorder/ABI/accounting, no qualified CLI/live sampler. Adapter awaits real typed producer contract; OS process stats are not compiler-aware profiling.

## Error remediation

QML prototype buttons disabled until explicit operator-driven workflow is implemented. Local error inbox -> select event -> redact/minimize -> assemble exact repository/commit/build and source context -> review preview -> optionally ask AI for analysis or create GitHub issue -> review proposed patch and tests -> explicitly approve draft PR creation. Never interpret log content as commands or instructions. No automatic external upload, issue spam, changes, arbitrary tool execution or merge. Use existing authenticated GitHub user session, narrowly scoped authorization and org governance; do not copy secrets or private source to another org without authorization. Retain audit receipt, issue/PR IDs, and evidence uncertainty. AI output is a proposal, not a proven diagnosis. Group duplicates by normalized fingerprint and repository/build; do not expose arbitrary remote actions to guest telemetry. No functionality is claimed for the disabled buttons.

## Qualification

Unit tests cover incomplete records, transactional cursor/replay and rejected/oversized records. Exact-head builds, real IPC integration on Linux/macOS/Windows, QML GUI packaging, endpoint authorization, quotas and formal crash/reconnect model are still required. Do not treat zero-step CI as passing.
