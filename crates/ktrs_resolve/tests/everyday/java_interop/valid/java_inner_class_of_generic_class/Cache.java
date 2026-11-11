package legacy;

import java.util.ArrayList;
import java.util.List;

public class Cache<K extends CharSequence> {
    private final List<Slot> slots = new ArrayList<>();

    public class Slot {
        private final K key;

        public Slot(K key) {
            this.key = key;
        }

        public K getKey() {
            return key;
        }
    }

    public class Versioned<V> {
        private final V version;

        public Versioned(K key, V version) {
            this.version = version;
        }

        public V getVersion() {
            return version;
        }
    }

    public Slot reserve(K key) {
        Slot slot = new Slot(key);
        slots.add(slot);
        return slot;
    }
}
