import java.util.List;

public interface Source {
    <T> List<T> load();
}
