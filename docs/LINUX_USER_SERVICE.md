# Linux per-user service (opt-in)

The daemon is not a GUI child. Install the Rust binaries into `~/.local/bin` and install the supplied **user** service; do not install as root or as a system-wide service. This uses systemd >= 250 and a trusted local filesystem. The daemon and listener use the same persistent subscriber capability file; it is not in their command arguments or environment. Runtime generation state is under the user runtime directory, separate from persistent spool/database state. Systemd owns service restart; the GUI does not launch or terminate the daemon.

From a trusted checkout, as the intended user:

```sh
cargo build --release --bins --no-default-features
install -d -m 700 "$HOME/.local/bin"
install -m 755 target/release/atto-locald target/release/atto-local-listen "$HOME/.local/bin/"
state="${XDG_STATE_HOME:-$HOME/.local/state}/atto-locald"
install -d -m 700 "$state" "$state/spool"
# Initial provisioning ONLY. Existing capability is never overwritten.
(umask 077; set -C; openssl rand -hex 16 > "$state/subscriber.token")
install -d -m 700 "$HOME/.config/systemd/user"
install -m 644 packaging/systemd/atto-locald.service "$HOME/.config/systemd/user/"
systemctl --user daemon-reload
systemctl --user enable --now atto-locald.service
```

Before provisioning, ensure these dedicated directories are real, private and owned by you; do not reuse existing unrelated paths, symlinks or a previously running manually configured daemon. If the token file already exists, do not regenerate it; verify its ownership, permissions and contents privately. The shell requires OpenSSL and a user systemd session with a valid XDG_RUNTIME_DIR. Systemd's user-manager state directory setting must agree with your shell's XDG_STATE_HOME; override the unit explicitly if the manager uses a different directory. The default executable location is intentionally fixed, not derived from an untrusted working directory or PATH.

Client example (do not set legacy ATTO_LOCALD_TOKEN):

```sh
unset ATTO_LOCALD_TOKEN ATTO_LOCALD_SOCKET
export ATTO_LOCALD_RUNTIME_DIR="$XDG_RUNTIME_DIR/atto-locald"
export ATTO_LOCALD_TOKEN_FILE="$state/subscriber.token"
"$HOME/.local/bin/atto-local-listen"
```

The same exported paths can be used by the Qt application. Producers explicitly use the private spool path. For durable capture, add a separate private checkpoint DB and optional finite reconnect budget. The service uses managed polling, not the separate producer wake socket.

`systemctl --user status atto-locald.service` and `journalctl --user -u atto-locald.service` report service state. Type=exec means process exec succeeded, not that IPC is ready; clients must wait for a valid discovery record and handshake. Restart on failure is rate limited (5 starts per 60 seconds, 2-second delay). After fixing a persistent configuration failure, use `systemctl --user reset-failed atto-locald.service` and `systemctl --user start atto-locald.service`. Stop with `systemctl --user disable --now atto-locald.service`; durable state remains intact. No service uses root privileges, TCP fallback, shell ExecStart, or a secret on the command line. Do not enable linger automatically; the user manager controls logout/boot behavior.

RuntimeDirectoryPreserve=yes deliberately avoids deleting cooperating lock/socket inodes on service stop/restart. Old generation sockets accumulate; offline cleanup is a separate operator task, never while a daemon may own the profile. State is never automatically deleted. The service unit has not been qualified under a live user manager; unit syntax and policy checks are not service lifecycle evidence. macOS launchd, Windows service ACL/SID/pipe security, and automatic desktop installation remain future work.
