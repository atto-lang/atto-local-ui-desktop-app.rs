# Unix database writer lease (candidate)

The daemon obtains a nonblocking exclusive flock before opening the subscriber socket or initializing SQLite. A canonical database pathname has one persistent sibling lease file with suffix .atto-locald.lock. The database directory must be private and owned by the effective user. Symlink/hardlinked database paths, unsafe lease files and lock collisions are refused. The lease is retained by running blocking ingestion/reconciliation tasks even when their async parent is aborted. Do not remove or rename the lock file while a daemon might exist.

This is a cooperating-process, per-database Unix lease, not a workstation-wide per-user singleton. It does not stop arbitrary writers, defend against a hostile same-user directory replacement, certify network filesystem locking or guarantee stale socket reclamation. Operator-provisioned private local filesystem is required. A crash releases the kernel lock but an old socket path may still need operator intervention; no manual unlink of existing sockets is added by this change. Windows named-pipe and single-writer qualification remain open. Keep the previous #9 replay-v1 candidate independent of this stricter database-directory requirement.

Tests cover exclusive acquisition, reopening without deleting the lease file, symlink rejection, and a second real daemon using another socket but the same database. They are not executed until a Rust runner passes.

## Reference safety model

Run `node tests/models/daemon_lease.mjs`. Two contenders for one lease, one queued/running blocking task per contender, normal completion, async cancellation and process crash. Exhaustive bounded reference: 11 states, 32 transitions, two mutations rejected (bypassing acquisition and releasing early during cancellation). This is not a proof of the Rust implementation, OS locking or liveness. Independent Linux flock probes passed for collision, SIGKILL release, retained descriptor, reacquisition without unlink and no-follow symlink refusal.
