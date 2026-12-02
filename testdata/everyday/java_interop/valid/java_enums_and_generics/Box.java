package legacy;

import java.util.function.Function;

public class Box<T> {
    private final T value;
    public Box(T value) { this.value = value; }
    public static <T> Box<T> of(T value) { return new Box<>(value); }
    public T get() { return value; }
    public <R> Box<R> map(Function<? super T, ? extends R> f) { return new Box<>(f.apply(value)); }
}
