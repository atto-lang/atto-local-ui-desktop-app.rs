# Native Qt 6 workbench
The native shell uses Qt Quick / QML and a thin C++ presentation adapter around the Rust atto-local-listen IPC client. This intentionally avoids a second IPC implementation and lets the Rust tools build without Qt. QML sees a bounded list model and connection status; no production tool actions exposed. CXX-Qt direct Rust QObject bindings remain an alternative, not implemented here.

Build Rust with cargo build --bins. Build Qt 6.5+ Quick/Qml with cmake -S native -B build/native and cmake --build build/native --config Release. Run the workstation with ATTO_LOCAL_LISTEN set to an absolute trusted built listener, and the operator-provisioned ATTO_LOCALD_SOCKET and ATTO_LOCALD_TOKEN environment values. Start daemon separately. Connect/Disconnect buttons control the listener. Reconnect clears and replays from 0; persistent database incarnation/cursor handling and OS service packaging are pending. The raw events are plain text, not trusted metrics or source code.

This bridge, Qt build, installed runner discovery and cross-platform packaging are unverified; don't deploy to untrusted local environments before IPC qualification.
