import socket, time, unittest
from daemon_snapshot import Frames

class FrameTests(unittest.TestCase):
    def test_split_and_coalesced(self):
        a,b = socket.socketpair()
        with a,b:
            b.sendall(b'{"type":"heartbeat"}\n{"rows":[]}\n')
            f=Frames(a)
            self.assertEqual(f.next(time.monotonic()+1),{'type':'heartbeat'})
            self.assertEqual(f.next(time.monotonic()+1),{'rows':[]})

    def test_eof_partial(self):
        a,b=socket.socketpair()
        with a,b:
            b.sendall(b'{"bad":'); b.shutdown(socket.SHUT_WR)
            with self.assertRaises(EOFError): Frames(a).next(time.monotonic()+1)

    def test_oversize(self):
        a,b=socket.socketpair()
        with a,b:
            b.sendall(b'x'*65537+b'\n')
            with self.assertRaises(ValueError): Frames(a).next(time.monotonic()+1)

    def test_nonobject(self):
        a,b=socket.socketpair()
        with a,b:
            b.sendall(b'[]\n')
            with self.assertRaises(ValueError): Frames(a).next(time.monotonic()+1)

    def test_timeout(self):
        a,b=socket.socketpair()
        with a,b:
            with self.assertRaises(TimeoutError): Frames(a).next(time.monotonic()+.03)
