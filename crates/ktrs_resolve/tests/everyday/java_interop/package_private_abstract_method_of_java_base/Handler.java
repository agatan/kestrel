package everyday.javabase;

public abstract class Handler {
    public String handle(String input) {
        return prepare(input);
    }

    abstract String prepare(String input);
}
