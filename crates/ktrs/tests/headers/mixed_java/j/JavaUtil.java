package headers.mixedjava.j;

import headers.mixedjava.KotlinValue;
import headers.mixedjava.KotlinService;

public final class JavaUtil {
    private JavaUtil() {}
    public static int twice(int x) { return x * 2; }
    public static java.util.List<String> names() { return java.util.Collections.emptyList(); }
    public static java.util.Map<String, Integer> counts() { return java.util.Collections.emptyMap(); }
    public static String[] array() { return new String[0]; }
    public static JavaBase create(String name) { return new JavaBase(name); }
    public static String use(KotlinValue value, KotlinService service) {
        return service.serve(value) + value.getLabel() + value.component1();
    }
}
