import java.nio.file.*;

public final class LifecycleTest {
    public static void main(String[] args) throws Exception {
        Path dir = Path.of(args[0]);
        if (args[1].equals("abrupt")) {
            new Lifecycle(dir, "abrupt-jvm");
            Runtime.getRuntime().halt(7);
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
