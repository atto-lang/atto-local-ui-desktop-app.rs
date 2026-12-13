# Local-only transport boundary (design requirement)

The native Atto workstation and atto-locald are separate from the remote Flutter deployment console and deployment control plane. Share versioned data formats, not credentials, authorization scopes or remotely callable deployment operations.

## Native profile

- Linux/macOS: filesystem Unix domain sockets in a private per-user runtime directory; Windows: local-only named pipes with owner-restricted ACL and remote clients rejected.
- Enforce peer identity on supported platforms, verify server identity, reject untrusted socket paths, and fail closed on connection or authentication failure. A socket is not a substitute for authentication, and does not isolate mutually untrusted processes under the same OS user.
- No TCP listener, automatic TCP fallback, HTTP server, or remote deployment credentials in the native profile. The existing Axum/Maud/HTMX preview must be separated into an explicitly launched optional development executable/package; it is not part of the native product's local-only security claim.
- Network-dependent AI/GitHub requests are separate, explicitly authorized outbound operations with redacted data; strict offline mode must not make them.

## Local containers

1. Prefer an explicitly enrolled per-producer append-only log directory mounted into the container; the host daemon reads it. Never mount the daemon state, native subscriber socket, production credentials or Docker control socket into an ordinary telemetry producer.
2. On Linux Docker Engine, a dedicated producer-only filesystem UDS can be shared through a narrowly scoped mount when the peer identity and UID mapping are verified. Do not expose privileged subscriber/control operations to the producer. A shared pathname is not sufficient across different kernels.
3. Docker Desktop Linux VMs may need a transport adapter across the host/VM boundary. Prefer file-based ingestion. If unavailable, an independently launched opt-in bridge may accept authenticated, encrypted, bounded telemetry on a specifically configured reachable interface. Bind/publish to loopback when the topology supports it; container loopback is not host loopback. Validate the actual host/VM route, firewall and peer identity. Never widen to all interfaces or silently retry TCP when UDS fails. No generic RPC, command execution, deployment, arbitrary SQL, or unrestricted query API on that bridge. Forward only validated producer events to the local ingestion channel.
4. The native UI remains on local IPC even when a container adapter is used. Remote deployment remains a separate authenticated service.

## Acceptance (not yet verified)

Native process listener inventory contains no TCP/UDP sockets; connection failures never cause network fallback; wrong-user/remote pipe and unauthenticated bridge requests rejected; container producers cannot subscribe to other processes or invoke privileged operations; independent Linux native/containers and macOS/Windows Docker Desktop tests; bridge disabled by default. Validate source-level dependencies, installed packaging, real OS sockets and identity checks. Existing prototype is not yet qualified against these requirements.

Implementation candidate: default Cargo features exclude Axum/Maud and the HTTP executable; both native Rust IPC entrypoints validate names, Unix parent owner/mode and Unix kernel peer effective UID. Windows local name validation is not Windows peer identity or remote-client rejection. No claim of a verified installed socket inventory, private directory race freedom or full Windows qualification. Browser preview is opt-in through --features browser-preview.
