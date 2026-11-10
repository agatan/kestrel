package legacy;

public class Formatter {
    public String format(long cents) {
        return (cents / 100) + "." + (cents % 100);
    }

    public static Formatter standard() {
        return new Formatter();
    }
}
