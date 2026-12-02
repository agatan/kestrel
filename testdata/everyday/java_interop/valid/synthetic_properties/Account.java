package legacy;

public class Account {
    public static final int MAX = 10;
    public static int created = 0;
    public int limit = 5;
    private String name;
    private final long id;
    private boolean active;

    public Account(String name, long id) {
        this.name = name;
        this.id = id;
    }

    public static Account of(String name) { return new Account(name, 0); }

    public String getName() { return name; }
    public void setName(String name) { this.name = name; }
    public long getId() { return id; }
    public boolean isActive() { return active; }
    public void setActive(boolean active) { this.active = active; }
    public boolean isLocked() { return !active; }
}
