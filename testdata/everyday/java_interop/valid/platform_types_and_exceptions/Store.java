package legacy;

import java.io.IOException;
import java.util.ArrayList;
import java.util.List;

public class Store {
    public String get(String key) { return key; }
    public void put(String key, String value) { }
    public void flush() throws IOException { }
    public List<String> keys() { return new ArrayList<>(); }
}
