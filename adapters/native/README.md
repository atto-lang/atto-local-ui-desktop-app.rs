# Linux native C host lifecycle pilot

A candidate host maintenance-path library for LLVM and Forge integration, not a compiler, guest runtime or user-facing CLI. Caller must own and serialize the publisher; use a fresh struct for open and close once. No network, signal, direct SQLite write, background thread or automatic exit claim. Exclusive 0600 append-only segment; fsync file and initial directory; local identity from procfs. The shared label helper admits valid UTF-8 scalars, excludes controls, bounds UTF-8 bytes and escapes quotes/backslashes; the C-string boundary cannot represent embedded NUL. No claim of physical power-loss durability, malicious same-user isolation, ancestor path race safety or native backend integration.

Run from this directory: cc -std=c11 -Wall -Wextra -Werror -fsanitize=undefined -O2 lifecycle.c labels.c test.c -o pilot && python3 test.py ./pilot. Linux local verification used GCC and Clang, O0 and O2, 3 scenarios per build (12 successful scenario executions). The four code/test Git blob IDs match tested local files. Actual Atto guest execution, real daemon integration, other OS profiles, and release qualification remain NOT_EXECUTED.

The revised publisher wiring requires a fresh lifecycle run; historical publisher blob evidence is not current. Standalone label tests passed locally.
