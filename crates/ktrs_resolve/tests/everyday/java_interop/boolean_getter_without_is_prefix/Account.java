package legacy;

public class Account {
    private final String name;
    private final boolean active;

    public Account(String name, boolean active) {
        this.name = name;
        this.active = active;
    }

    public String getName() { return name; }
    public boolean isActive() { return active; }
}
