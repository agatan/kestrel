package legacy;

public class Describer {
    public String describe(int value) { return "int"; }
    public String describe(Integer value) { return "Integer"; }
    public static String size(long value) { return "long"; }
    public static String size(Long value) { return "Long"; }
    public String flag(boolean value) { return "boolean"; }
    public String flag(Boolean value) { return "Boolean"; }
}
