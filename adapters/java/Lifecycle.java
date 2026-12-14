import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.channels.FileChannel;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.nio.file.attribute.PosixFilePermissions;
import java.util.UUID;

/** Linux JVM host pilot. Call on a maintenance path, never an actor hot path. */
public final class Lifecycle implements AutoCloseable {
    private final FileChannel file;
    public final Path path;
    private final String instance, identity, app;
    private final long pid;
    private long seq;
    private boolean closed;

    private static String quote(String s) {
        return "\"" + s.replace("\\", "\\\\").replace("\"", "\\\"") + "\"";
    }

    private static boolean label(String s) {
        return s != null && !s.isEmpty() && s.length() <= 256 &&
            s.chars().allMatch(c -> c >= 32 && c <= 126);
    }

    public Lifecycle(Path directory, String app) throws IOException {
        if (!System.getProperty("os.name").equals("Linux")) throw new IOException("Linux required");
        if (!label(app) || !directory.isAbsolute()) throw new IOException("invalid enrollment");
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
            var bytes = ByteBuffer.wrap(line.getBytes(StandardCharsets.UTF_8));
            while (bytes.hasRemaining()) if (file.write(bytes) <= 0) throw new IOException("short write");
            file.force(true);
            seq = next;
        } catch (IOException | RuntimeException e) {
            try { close(); } catch (IOException suppressed) { e.addSuppressed(suppressed); }
            throw e;
        }
    }

    public synchronized void heartbeat() throws IOException { emit("heartbeat"); }
    public synchronized void exit() throws IOException { emit("exit"); close(); }
    @Override public synchronized void close() throws IOException {
        if (!closed) { closed = true; file.close(); }
    }
}
