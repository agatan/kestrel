package legacy.config;

public final class Settings {
    public static final String DEFAULT_REGION = System.getenv("REGION");

    public static String fallbackZone() {
        return System.getenv("ZONE");
    }
}
