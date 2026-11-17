package legacy.model;

public record Entry<K>(K id, int count) implements Identified<K> {}
