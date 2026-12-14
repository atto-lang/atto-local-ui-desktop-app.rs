# Atto Local UI

Local-first Rust SSR workbench: Axum 0.8, Maud 0.27, HTMX 2.0.11 (vendored), bundled SQLite. No Node build, CDN, remote web service, or guest runtime. Native Qt/QML uses the separate Rust listener; the optional browser preview requires the browser-preview feature and is excluded from default builds.

## Native product: daemon and desktop client

This repository owns and ships the Rust local IPC daemon (`atto-locald`) alongside the desktop application and its Rust IPC client (`atto-local-listen`). The daemon is an independent per-user process: closing the GUI must not stop the daemon. The native Qt/QML shell consumes the local subscriber stream through the Rust listener; it does not run a second server.

- Linux/macOS: filesystem Unix domain sockets (UDS) under a private user-owned directory.
- Windows: local named-pipe prototype; identity and ACL qualification remain open.
- Subscriber endpoint: telemetry replay and live events; optional separate Unix producer endpoint: spool wake hints only.
- The daemon is the sole telemetry database writer. No TCP/HTTP fallback or remote deployment controls in the native profile.

See [local daemon](docs/LOCAL_DAEMON.md), [transport boundary](docs/LOCAL_TRANSPORT_BOUNDARY.md), and [process registry](docs/PROCESS_REGISTRY.md). The browser preview below is optional and separate from the native product.

Linux: [opt-in systemd user service](docs/LINUX_USER_SERVICE.md), with [private subscriber capability file](docs/CAPABILITY_FILE.md).

## Optional browser preview development run

Build and install a compatible atto-index binary from [atto-index.rs](https://github.com/atto-lang/atto-index.rs). In your Atto workspace run `atto-index update .` using a compatible compiler (or use the index project's documented fixture ingestion smoke test). Then:

```sh
ATTO_UI_DB=/absolute/workspace/.atto/index/static.sqlite \
ATTO_UI_INDEX=/absolute/path/to/atto-index \
cargo run --release --features browser-preview --bin atto-local-ui
```

Open the private URL printed to stderr. Defaults: .atto/index/static.sqlite in the current directory and atto-index on the operator's PATH. Ctrl-C stops the server. The pinned bundled flags2env parser accepts --db and --index (explicit CLI overrides environment). Formal launcher registration and installed behavior remain unqualified. No automatic indexing or compiler invocation by the UI.

## Architecture

- Axum: IPv4 loopback, ephemeral port, per-launch random session URL, exact Host and Origin checks, no cross-site fetches, no caching/referrers, strict CSP.
- Maud: escaped server-rendered HTML, including compiler-derived text and JSON; HTMX fetches HTML fragments, and plain GET forms also work.
- SQLite: existing schema v1, read-only/query-only, fixed parameterized path filter, snapshot generation, 100-row cap, cooperative query budget. The UI never migrates or writes the index.
- AttoIndex: installed binary, typed aql-preview commands for manifest, symbol, references, callers and callees. No arbitrary SQL or command selection via HTTP; bounded process output, timeout and concurrency. Raw structured evidence is displayed without upgrading uncertainty into proof.

The session URL is a bearer capability for the browser session, not OS-user authentication. Do not share it, expose the port, or use an untrusted binary/workspace. The URL can be retained by browser history; it becomes invalid when the server exits. Browser/OS sandboxing and malicious SQLite input are outside this initial trust model. Independent SQLite browsing and CLI query results may be from different snapshots if an external updater is running.

## Tests and follow-up

`cargo test --all-targets` exercises SQLite reads, absent-file behavior, typed query construction, HTML escaping, HTTP routing and fragment responses. CI builds and tests on Linux, macOS and Windows. Actual compiler-generated index interoperability, process failure/timeout integration, native packaging, CLI dispatch, dependency lockfile generation and browser E2E are qualification follow-ups. This bootstrap is not a release.

HTMX upstream: https://github.com/bigskysoftware/htmx/tree/v2.0.11 ; license in assets/HTMX-LICENSE.txt.

Organization policy: [AGENTS.md](https://github.com/atto-lang/.github/blob/main/AGENTS.md).

Daemon accepts one log or a directory of separate producer JSONL segments. See [daemon design](docs/LOCAL_DAEMON.md) and [qualification](docs/QUALIFICATION.md).

Default build: `cargo build --release --bins` produces local daemon and listener, not the HTTP preview. Native IPC requires an absolute private Unix socket directory or a local Windows pipe name. Unix entry points check the parent directory and kernel peer effective UID. Path race resistance, stronger server identity, Windows peer identity/ACLs and installed socket inventory remain qualification blockers.
