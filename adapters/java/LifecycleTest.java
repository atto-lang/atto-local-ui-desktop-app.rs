import java.nio.file.*;

public final class LifecycleTest {
    public static void main(String[] args) throws Exception {
        Path dir = Path.of(args[0]);
        if (args[1].equals("abrupt")) {
            new Lifecycle(dir, "abrupt-jvm");
            Runtime.getRuntime().halt(7);
        }
        if (args[1].equals("seal")) {
            try (var lifecycle = new Lifecycle(dir, "seal-jvm")) {
                lifecycle.heartbeat();
                lifecycle.exitAndSeal();
                try { lifecycle.heartbeat(); throw new AssertionError("accepted after seal"); }
                catch (java.io.IOException expected) { }
                try { lifecycle.exitAndSeal(); throw new AssertionError("sealed twice"); }
                catch (java.io.IOException expected) { }
            }
            return;
        }
        if (args[1].equals("seal_collision")) {
            try (var lifecycle = new Lifecycle(dir, "collision-jvm")) {
                lifecycle.heartbeat();
                Path target = lifecycle.path.resolveSibling(lifecycle.path.getFileName().toString().replace(".jsonl", ".seal.json"));
                Files.writeString(target, "untouched", StandardOpenOption.CREATE_NEW, StandardOpenOption.WRITE);
                try { lifecycle.exitAndSeal(); throw new AssertionError("overwrote seal"); }
                catch (java.nio.file.FileAlreadyExistsException expected) { }
                if (!Files.readString(target).equals("untouched")) throw new AssertionError("changed existing receipt");
                try { lifecycle.heartbeat(); throw new AssertionError("accepted after seal refusal"); }
                catch (java.io.IOException expected) { }
            }
            return;
        }
        if (args[1].equals("reject")) {
            try { new Lifecycle(dir, "rejected"); throw new AssertionError("accepted public directory"); }
            catch (java.io.IOException expected) { return; }
        }
        try (var lifecycle = new Lifecycle(dir, "billing-\"jvm\\test")) {
            lifecycle.heartbeat(); lifecycle.exit();
            try { lifecycle.heartbeat(); throw new AssertionError("accepted after exit"); }
            catch (java.io.IOException expected) { }
        }
        try { new Lifecycle(dir, "bad\nname"); throw new AssertionError("accepted control char"); }
        catch (java.io.IOException expected) { }
    }
}
