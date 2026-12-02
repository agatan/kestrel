package legacy;

public interface Named {
    String name();
    default String display() { return "[" + name() + "]"; }
}
