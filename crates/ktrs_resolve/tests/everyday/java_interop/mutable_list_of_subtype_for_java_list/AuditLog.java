import java.util.List;
import java.util.Map;

public class AuditLog {
    public static void appendMarker(List<Object> entries) {
        entries.add(new Object());
    }

    public static void appendDefaults(Map<String, Object> values) {
        values.put("created", new Object());
    }
}
