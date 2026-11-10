package legacy;

public interface EventListener {
    void onEvent(String name);
    void onError(Throwable error);
}
