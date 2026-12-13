# Workstation qualification backlog

No exact-head Rust/Qt build has yet passed. Source org runner admission has returned zero executed steps; never count those as tests. Run cargo test --all-targets, then explicitly execute the real compiler lane:

    ATTO_TEST_ATTOC=/absolute/attoc ATTO_TEST_INDEX=/absolute/atto-index ATTO_TEST_SOURCE=/absolute/known-compatible.atto cargo test --test real_index -- --ignored

The real lane must use independently verified compiler/index builds and accepted compiler facts; record both SHAs and actual output. A test marked ignored is NOT_EXECUTED. Add backend-specific positive/negative fixtures, and a real facts/coverage join.

P0: verify flags2env pinned dependency on Linux/macOS/Windows, help, explicit argv precedence, reject unknowns, launcher route registration, release catalog/lockfile; IPC permissions and peer/server identity; stress/crash/partial-write/reconnect tests.
P1: native bridge and QML packaging; typed tool adapters and precise build/snapshot joins; graph and source browser with escaped content; actor flow and ownership/suspension from supported compiler facts only; explicit refresh progress; workspace-scoped credentials and directories.
P2: verified error grouping (repository/build/semantic ID/code), operator-approved redacted AI analysis and GitHub draft issue/PR; runtime coverage and proof evidence explorer; multi-workspace UI; rotation/retention using explicit segment identity and durable cursors; signed platform packages and per-user service lifecycle.

Native shell candidate in native/ uses a thin Qt QProcess adapter and Rust listener. CXX-Qt direct QObject bindings remain unimplemented. The finite reference replay model checks an abstract atomic transaction and a one-record unacknowledged window; it is not proof of SQLite, the implementation, socket framing, or the actual larger send window. No package qualification.
