"""Reference preflight on actual files and SQLite, not the production Rust code."""
import hashlib, os, pathlib, sqlite3, stat, tempfile, unittest


def digest(data):
    return hashlib.sha256(data).digest()


def preflight(conn, path, epoch, seal_len, seal_hash):
    if conn.execute('select epoch from identity').fetchone() != (epoch,):
        raise ValueError('epoch')
    row = conn.execute('select offset, file_key, anchor from cursor where path=?', (str(path),)).fetchone()
    if not row or row[0] != seal_len or not 0 <= seal_len <= 64*1024*1024:
        raise ValueError('cursor')
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC)
    with os.fdopen(fd, 'rb') as f:
        m = os.fstat(f.fileno())
        if not stat.S_ISREG(m.st_mode) or m.st_nlink != 1 or m.st_uid != os.geteuid() or m.st_mode & 0o077:
            raise ValueError('unsafe file')
        if row[1] != f'{m.st_dev}:{m.st_ino}' or m.st_size != seal_len:
            raise ValueError('file identity or size')
        data = f.read(seal_len+1)
        after = os.fstat(f.fileno())
        if (after.st_size, after.st_mtime_ns, after.st_ctime_ns) != (m.st_size, m.st_mtime_ns, m.st_ctime_ns):
            raise ValueError('changed while reading')
        if len(data) != seal_len or digest(data[-128:]) != row[2] or digest(data) != seal_hash:
            raise ValueError('digest')
        if path.lstat().st_ino != m.st_ino or path.lstat().st_dev != m.st_dev:
            raise ValueError('path changed')
        return digest(data)


class Tests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.tmp.name)
        self.path = self.root/'segment.jsonl'
        self.raw = b'x'*256+b'\n'
        self.path.write_bytes(self.raw); self.path.chmod(0o600)
        self.db = sqlite3.connect(self.root/'db.sqlite')
        self.db.executescript('create table identity(epoch text); insert into identity values (\'old\'); create table cursor(path text, offset integer, file_key text, anchor blob);')
        m = self.path.stat()
        self.db.execute('insert into cursor values(?,?,?,?)', (str(self.path),len(self.raw),f'{m.st_dev}:{m.st_ino}',digest(self.raw[-128:])))
        self.db.commit()
    def tearDown(self):
        self.db.close(); self.tmp.cleanup()
    def check(self, **kwargs):
        args = dict(epoch='old',seal_len=len(self.raw),seal_hash=digest(self.raw)); args.update(kwargs)
        return preflight(self.db,self.path,**args)
    def test_valid_no_mutation(self):
        before = self.db.total_changes
        self.assertEqual(self.check(),digest(self.raw)); self.assertEqual(self.db.total_changes,before); self.assertEqual(self.path.read_bytes(),self.raw)
    def test_uncommitted(self):
        self.path.write_bytes(self.raw+b'partial')
        with self.assertRaises(ValueError): self.check()
    def test_wrong_epoch(self):
        with self.assertRaises(ValueError): self.check(epoch='new')
    def test_replacement(self):
        self.path.rename(self.root/'held'); self.path.write_bytes(self.raw); self.path.chmod(0o600)
        with self.assertRaises(ValueError): self.check()
    def test_earlier_rewrite_outside_anchor(self):
        self.path.write_bytes(b'y'+self.raw[1:])
        with self.assertRaises(ValueError): self.check()
    def test_wrong_seal(self):
        with self.assertRaises(ValueError): self.check(seal_hash=b'0'*32)
    def test_hardlink(self):
        os.link(self.path,self.root/'alias')
        with self.assertRaises(ValueError): self.check()
    def test_symlink(self):
        self.path.rename(self.root/'held'); self.path.symlink_to(self.root/'held')
        with self.assertRaises(OSError): self.check()

if __name__ == '__main__': unittest.main(verbosity=2)
