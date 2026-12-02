package legacy;

public class Invoice {
    private final long id;
    private long total;

    public Invoice(long id) { this.id = id; }

    public long getId() { return id; }
    public long getTotal() { return total; }
    public void setTotal(long total) { this.total = total; }
}
