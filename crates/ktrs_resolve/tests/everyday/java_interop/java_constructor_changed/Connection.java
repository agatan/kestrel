package legacy;

public class Connection {
    private final String host;
    private final int port;

    public Connection(String host, int port) {
        this.host = host;
        this.port = port;
    }

    public String describe() { return host + ":" + port; }
}
