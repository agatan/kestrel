import java.util.Collection;
import java.util.List;
import java.util.Map;

public class AuditLog {
    public static void appendMarker(List<Object> entries) {
        entries.add(new Object());
    }

    public static int count(List<? extends Object> entries) {
        return entries.size();
    }

    public static void appendDefaults(Map<String, Object> values) {
        values.put("created", new Object());
    }

    public static <T> void addAll(Collection<T> target, List<T> source) {
        target.addAll(source);
    }

    public static void raw(List entries) {
    }
}
