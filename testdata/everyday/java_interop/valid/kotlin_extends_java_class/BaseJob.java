package legacy;

public abstract class BaseJob {
    private final String name;
    protected int attempts;

    protected BaseJob(String name) { this.name = name; }

    public String getName() { return name; }
    protected void log(String message) { }
    public int priority() { return 0; }
}
