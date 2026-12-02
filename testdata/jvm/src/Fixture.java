package fx;

import java.io.IOException;
import java.lang.annotation.*;
import java.util.List;
import java.util.Map;

@Retention(RetentionPolicy.RUNTIME)
@Target({ElementType.TYPE_USE})
@interface Nullable {}

@Retention(RetentionPolicy.CLASS)
@interface Info {
    String name() default "dflt";
    int[] values() default {1, 2};
    ElementType kind() default ElementType.FIELD;
    Class<?> type() default Object.class;
    Retention nested() default @Retention(RetentionPolicy.SOURCE);
    char c() default 'x';
    long l() default 1L << 40;
    double d() default 2.5;
}

@Info(name = "cls", values = {3})
public class Fixture<K extends Comparable<? super K>, V> implements Comparable<Fixture<K, V>> {
    public static final int CONST = 42;
    public static final String SCONST = "he\u0000llo😀";
    @Deprecated
    public List<@Nullable String> names;
    public Fixture<K, ? extends V>.Gen<String>[] entries;
    public class Gen<X> {}

    public <T extends Exception> void run(@Info final int count, String label) throws IOException, T {
        Runnable r = new Runnable() { public void run() {} };
    }

    public int compareTo(Fixture<K, V> o) { return 0; }

    public class Inner {}

    public sealed interface Shape permits Circle, Square {}
    public record Circle(@Nullable String name, int radius) implements Shape {}
    public static final class Square implements Shape {}
    public enum Color { RED, GREEN }
}
