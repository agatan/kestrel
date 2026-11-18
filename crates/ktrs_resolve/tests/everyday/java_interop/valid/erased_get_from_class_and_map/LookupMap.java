import java.util.AbstractMap;
import java.util.Map;
import java.util.Set;

public class LookupMap<K, V> extends Lookup<K, V> implements Map<K, V> {
    private final Map<K, V> values = new java.util.HashMap<>();

    @Override public V get(Object key) { return values.get(key); }
    @Override public int size() { return values.size(); }
    @Override public boolean isEmpty() { return values.isEmpty(); }
    @Override public boolean containsKey(Object key) { return values.containsKey(key); }
    @Override public boolean containsValue(Object value) { return values.containsValue(value); }
    @Override public V put(K key, V value) { return values.put(key, value); }
    @Override public V remove(Object key) { return values.remove(key); }
    @Override public void putAll(Map<? extends K, ? extends V> m) { values.putAll(m); }
    @Override public void clear() { values.clear(); }
    @Override public Set<K> keySet() { return values.keySet(); }
    @Override public java.util.Collection<V> values() { return values.values(); }
    @Override public Set<Map.Entry<K, V>> entrySet() { return values.entrySet(); }
}
