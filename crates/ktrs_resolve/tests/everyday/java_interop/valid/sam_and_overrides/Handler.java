package legacy;

public class Handler {
    public boolean handle(String id) { return !id.isEmpty(); }
    public String describe() { return "handler"; }
}
