package legacy;

import org.jetbrains.annotations.NotNull;

public class Greeter {
    @NotNull
    public String greet(@NotNull String name) {
        return "Hello, " + name;
    }
}
