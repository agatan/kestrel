package app;

import kotlin.coroutines.Continuation;

public interface Loader {
    <T extends Object> Object load(T key, Continuation<T> completion);

    Object name(Continuation<? super String> completion);

    int size();
}
