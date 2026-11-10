package legacy;

import java.util.concurrent.Callable;

public class Over {
    public String width(int v) { return "int"; }
    public String width(long v) { return "long"; }
    public String ratio(float v) { return "float"; }
    public String ratio(double v) { return "double"; }
    public String symbol(char v) { return "char"; }
    public String symbol(int v) { return "int"; }
    public String any(Object v) { return "Object"; }
    public String any(String v) { return "String"; }
    public String items(int... v) { return "varargs"; }
    public String items(int v) { return "int"; }
    public String array(int[] v) { return "array"; }
    public String array(Integer[] v) { return "boxed array"; }
    public String boxed(Integer v) { return "Integer"; }
    public String boxed(Object v) { return "Object"; }
    public String mixed(int v, String s) { return "int"; }
    public String mixed(Integer v, Object s) { return "Integer"; }
    public String run(Runnable task) { return "runnable"; }
    public <T> String run(Callable<T> task) { return "callable"; }
}
