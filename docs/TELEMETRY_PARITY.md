# Telemetry loss parity: host consumer candidate

The desktop must preserve exact, lower-bound and unknown loss, including at maximum and on overflow. Never infer no loss from an absent receipt. Do not use a count to prove guest execution completeness. Normalize only explicitly typed, authenticated producer profiles and exact disjoint evidence windows; do not aggregate scopes by PID/name. Decimal string wire representation avoids u64 precision loss in QML/JS.

Inspected candidate PRs (not merged or qualified here):
- Rust/Wasm host atto-source.rs#2055, e6661e06922fd74bf458ff69b81aaa707564b7e1: typed Exact/AtLeast drain, maximum 2^53-1, legacy drain unchanged.
- JVM atto-source.java#3728, 37031eb9eabc379035162b8b3e43ddb1158891f6: packed atomic report, maximum i32::MAX; existing legacy receipt does not expose flag.
- LLVM atto-source.llvm#2285, 38de06267ce6d5bb332585b13ccfd274487c98e4: separate native same-carrier snapshot, maximum u64::MAX, legacy layout unchanged.
- atto-source.wasm, .net, .forge: no matching candidate found in the inspected first page of open PRs; unknown, not unsupported or parity-certified.

src/loss.rs provides a shared host-side candidate normalization and aggregation vocabulary; not connected to live producer adapters. Source inspection and bounded arithmetic tests do not prove guest execution, race freedom or cross-backend parity. Require exact-build producer receipts, loss boundary tests, disabled instrumentation equivalence, disjoint scope proof, concurrent/crash tests and real UI integration before claiming parity. Keep existing upstream PRs canonical and reconcile overlapping work before merge.
