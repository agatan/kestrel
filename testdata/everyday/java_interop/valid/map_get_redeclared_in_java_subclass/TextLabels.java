import java.util.Collection;
import java.util.HashMap;
import java.util.Map;
import java.util.Set;

public class TextLabels extends Labels<String> {
    private final Map<String, String> values = new HashMap<>();

    @Override public String get(Object key) { return values.get(key); }
    @Override public int size() { return values.size(); }
    @Override public boolean isEmpty() { return values.isEmpty(); }
    @Override public boolean containsKey(Object key) { return values.containsKey(key); }
    @Override public boolean containsValue(Object value) { return values.containsValue(value); }
    @Override public String put(String key, String value) { return values.put(key, value); }
    @Override public String remove(Object key) { return values.remove(key); }
    @Override public void putAll(Map<? extends String, ? extends String> m) { values.putAll(m); }
    @Override public void clear() { values.clear(); }
    @Override public Set<String> keySet() { return values.keySet(); }
    @Override public Collection<String> values() { return values.values(); }
    @Override public Set<Map.Entry<String, String>> entrySet() { return values.entrySet(); }
}
