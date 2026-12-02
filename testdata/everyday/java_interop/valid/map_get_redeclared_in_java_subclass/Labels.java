import java.util.Map;

public abstract class Labels<T> implements Map<String, T> {
    @Override
    public abstract T get(Object key);
}
