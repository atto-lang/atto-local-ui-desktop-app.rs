import java.nio.charset.StandardCharsets;

/** Same Unicode scalar and UTF-8 byte limits as the lifecycle consumer. */
final class Labels {
    private Labels() {}
    static boolean valid(String value, int limit) {
        return value != null && !value.isEmpty() &&
            value.codePoints().noneMatch(c -> Character.isISOControl(c) || c >= 0xd800 && c <= 0xdfff) &&
            value.getBytes(StandardCharsets.UTF_8).length <= limit;
    }
}
