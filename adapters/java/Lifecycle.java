import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.channels.FileChannel;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.nio.file.attribute.PosixFilePermissions;
import java.util.UUID;
import java.util.HexFormat;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;

/** Linux JVM host pilot. Call on a maintenance path, never an actor hot path. */
public final class Lifecycle implements AutoCloseable {
    private final FileChannel file;
    public final Path path;
    private final String instance, identity, app;
    private final long pid;
    private long seq;
    private boolean closed;
    private long size;
    private static final long MAX_SEAL_BYTES = 64L * 1024 * 1024;
    private final MessageDigest hash = sha256();
    private static MessageDigest sha256() {
        try { return MessageDigest.getInstance("SHA-256"); }
        catch (NoSuchAlgorithmException e) { throw new AssertionError(e); }
    }

    private static String quote(String s) {
        return "\"" + s.replace("\\", "\\\\").replace("\"", "\\\"") + "\"";
    }


    public Lifecycle(Path directory, String app) throws IOException {
        if (!System.getProperty("os.name").equals("Linux")) throw new IOException("Linux required");
        if (!Labels.valid(app,256) || !directory.isAbsolute()) throw new IOException("invalid enrollment");
        var attrs = Files.readAttributes(directory, "unix:uid,mode,isDirectory", LinkOption.NOFOLLOW_LINKS);
        var status = Files.readAllLines(Path.of("/proc/self/status")).stream()
            .filter(s -> s.startsWith("Uid:")).findFirst().orElseThrow();
        int euid = Integer.parseUnsignedInt(status.substring(4).trim().split("\\s+")[1]);
        if (!Boolean.TRUE.equals(attrs.get("isDirectory")) || !attrs.get("uid").equals(euid) ||
            (((Integer) attrs.get("mode")) & 077) != 0) throw new IOException("private owned directory required");
        this.app = app;
        pid = ProcessHandle.current().pid();
        var raw = Files.readString(Path.of("/proc/self/stat"));
        int end = raw.lastIndexOf(") ");
        if (end < 0 || !raw.startsWith(pid + " (")) throw new IOException("invalid stat");
        long ticks = Long.parseLong(raw.substring(end + 2).trim().split("\\s+")[19]);
        if (ticks <= 0) throw new IOException("invalid birth identity");
        String boot = Files.readString(Path.of("/proc/sys/kernel/random/boot_id")).trim();
        String ns = Files.readSymbolicLink(Path.of("/proc/self/ns/pid")).toString();
        if (!boot.matches("[0-9a-fA-F-]{36}") || !ns.matches("pid:\\[\\d+\\]")) throw new IOException("invalid identity");
        identity = "{\"boot_id\":" + quote(boot) + ",\"pid_namespace\":" + quote(ns) + ",\"start_ticks\":" + ticks + "}";
        instance = UUID.randomUUID().toString();
        path = directory.resolve(instance + ".jsonl");
        file = FileChannel.open(path, java.util.Set.of(StandardOpenOption.CREATE_NEW, StandardOpenOption.WRITE),
            PosixFilePermissions.asFileAttribute(PosixFilePermissions.fromString("rw-------")));
        emit("start");
    }

    private void emit(String phase) throws IOException {
        if (closed || seq == Long.MAX_VALUE) throw new IOException("closed or exhausted publisher");
        long next = seq + 1;
        String line = "{\"v\":1,\"instance\":" + quote(instance) + ",\"pid\":" + pid +
            ",\"seq\":" + next + ",\"timestamp_ms\":" + System.currentTimeMillis() +
            ",\"kind\":\"lifecycle\",\"data\":{\"phase\":" + quote(phase) + ",\"identity\":" + identity +
            ",\"app\":" + quote(app) + ",\"backend\":\"java\"}}\n";
        try {
            byte[] raw = line.getBytes(StandardCharsets.UTF_8);
            var bytes = ByteBuffer.wrap(raw);
            while (bytes.hasRemaining()) if (file.write(bytes) <= 0) throw new IOException("short write");
            file.force(true);
            seq = next;
            if (size <= MAX_SEAL_BYTES) {
                size += raw.length;
                if (size <= MAX_SEAL_BYTES) hash.update(raw);
            }
        } catch (IOException | RuntimeException e) {
            try { close(); } catch (IOException suppressed) { e.addSuppressed(suppressed); }
            throw e;
        }
    }

    public synchronized void heartbeat() throws IOException { emit("heartbeat"); }
    public synchronized void exit() throws IOException { emit("exit"); close(); }
    /** Explicit cooperative seal; legacy exit and close do not publish one. */
    public synchronized Path exitAndSeal() throws IOException {
        exit();
        if (size > MAX_SEAL_BYTES) throw new IOException("segment exceeds seal byte budget");
        Path directory = path.getParent();
        Path target = directory.resolve(instance + ".seal.json");
        String receipt = "{\"v\":1,\"instance\":" + quote(instance) +
            ",\"segment\":" + quote(instance + ".jsonl") + ",\"bytes\":" + quote(Long.toString(size)) +
            ",\"sha256\":" + quote(HexFormat.of().formatHex(hash.digest())) + "}\n";
        try (var dir = FileChannel.open(directory, StandardOpenOption.READ, LinkOption.NOFOLLOW_LINKS)) {
            dir.force(true);
            Path tmp = Files.createTempFile(directory, "." + instance + ".", ".seal.tmp",
                PosixFilePermissions.asFileAttribute(PosixFilePermissions.fromString("rw-------")));
            try {
                try (var seal = FileChannel.open(tmp, StandardOpenOption.WRITE, LinkOption.NOFOLLOW_LINKS)) {
                    var bytes = ByteBuffer.wrap(receipt.getBytes(StandardCharsets.UTF_8));
                    while (bytes.hasRemaining()) if (seal.write(bytes) <= 0) throw new IOException("short seal write");
                    seal.force(true);
                }
                Files.createLink(target, tmp); // atomic no-replace publication
                Files.delete(tmp);
                dir.force(true);
                return target;
            } finally { Files.deleteIfExists(tmp); }
        }
    }

    @Override public synchronized void close() throws IOException {
        if (!closed) { closed = true; file.close(); }
    }
}
