import java.util.AbstractMap;
import java.util.HashMap;
import java.util.Map;
import java.util.Set;

public class Headers extends AbstractMap<String, String> {
    private final Map<String, String> values = new HashMap<>();

    @Override public String get(Object key) { return values.get(key); }
    @Override public String put(String key, String value) { return values.put(key, value); }
    @Override public Set<Map.Entry<String, String>> entrySet() { return values.entrySet(); }
}
