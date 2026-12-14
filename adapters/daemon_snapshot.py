"""Linux integration observer for the actual atto-locald executable (v0 local IPC)."""
import json
import os
from pathlib import Path
import secrets
import socket
import sqlite3
import struct
import subprocess
import time


class Frames:
    def __init__(self, sock):
        self.sock = sock
        self.pending = bytearray()

    def next(self, deadline):
        while True:
            end = self.pending.find(b'\n')
            if end >= 0:
                if end > 65536:
                    raise ValueError('oversized IPC frame')
                data = bytes(self.pending[:end])
                del self.pending[:end + 1]
                result = json.loads(data)
                if not isinstance(result, dict):
                    raise ValueError('expected object frame')
                return result
            if len(self.pending) > 65536:
                raise ValueError('oversized IPC frame')
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError('IPC frame deadline')
            self.sock.settimeout(remaining)
            chunk = self.sock.recv(8192)
            if not chunk:
                raise EOFError('daemon disconnected')
            self.pending.extend(chunk)


class DaemonProbe:
    def __init__(self, executable, work, spool):
        self.db = work / 'events.sqlite'
        self.path = work / 's.sock'
        self.child = None
        self.sock = None
        # Startup must work before any publisher has created its first segment.
        if any(spool.iterdir()):
            raise AssertionError('fixture spool must start empty')
        token = secrets.token_hex(16)
        env = dict(os.environ)
        for key in tuple(env):
            if key.startswith('ATTO_LOCALD_'):
                del env[key]
        env.update(ATTO_LOCALD_LOG=str(spool), ATTO_LOCALD_DB=str(self.db),
                   ATTO_LOCALD_SOCKET=str(self.path), ATTO_LOCALD_TOKEN=token)
        try:
            self.child = subprocess.Popen([str(Path(executable).resolve(strict=True))], env=env,
                                          stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL)
            deadline = time.monotonic() + 15
            while True:
                if self.child.poll() is not None:
                    raise RuntimeError(f'daemon exited: {self.child.returncode}')
                self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                self.sock.settimeout(1)
                try:
                    self.sock.connect(str(self.path))
                    break
                except (FileNotFoundError, ConnectionRefusedError):
                    self.sock.close()
                    self.sock = None
                    if time.monotonic() >= deadline:
                        raise TimeoutError('daemon socket startup')
                    time.sleep(.05)
            self.sock.sendall(token.encode('ascii') + struct.pack('>Q', 0))
            self.frames = Frames(self.sock)
        except BaseException:
            self.close()
            raise

    def close(self):
        if self.sock is not None:
            self.sock.close()
        if self.child is not None and self.child.poll() is None:
            self.child.terminate()
            try:
                self.child.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.child.kill()
                self.child.wait(timeout=5)

    def expect(self, instance, pid, status, exited, app, backend):
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            frame = self.frames.next(deadline)
            if frame.get('type') != 'process_snapshot':
                continue
            if frame['truncated']:
                raise AssertionError('fixture inventory unexpectedly truncated')
            for row in frame['rows']:
                if row['instance'] != instance:
                    continue
                assert row['pid'] == pid
                assert row['app'] == app and row['backend'] == backend
                if (row['status'] == status and row['observation_fresh'] is True
                        and row['reported_exit'] is exited):
                    return
        raise TimeoutError(f'expected registry status {status}')

    def verify_database(self, instance, pid, exited, status, app, backend):
        with sqlite3.connect(self.db.as_uri() + '?mode=ro', uri=True) as conn:
            result = conn.execute('SELECT pid, last_seq, reported_exit, observed, app, backend FROM process_registry WHERE instance=?',
                                  (instance,)).fetchone()
            assert result == (pid, f'{3 if exited else 1:020}', int(exited), status, app, backend), result
