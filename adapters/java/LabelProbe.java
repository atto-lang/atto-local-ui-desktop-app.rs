import java.io.*;
import java.nio.ByteBuffer;
import java.nio.charset.*;
import java.util.HexFormat;
public final class LabelProbe {
    public static void main(String[] args) throws IOException {
        var reader = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
        for (String line; (line = reader.readLine()) != null;) {
            String[] parts = line.split(" ", -1);
            byte[] bytes = HexFormat.of().parseHex(parts[1]);
            String value;
            try { value = StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(bytes)).toString(); }
            catch (CharacterCodingException e) { System.out.println("reject"); continue; }
            if (!Labels.valid(value, Integer.parseInt(parts[0]))) { System.out.println("reject"); continue; }
            System.out.println("\"" + value.replace("\\", "\\\\").replace("\"", "\\\"") + "\"");
        }
    }
}
