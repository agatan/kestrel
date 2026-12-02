package legacy;

public interface Callback {
    void onSuccess(String result);
    void onFailure(Throwable error);
}
