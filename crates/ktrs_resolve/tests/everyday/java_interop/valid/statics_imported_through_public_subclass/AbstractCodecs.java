package legacy.codec;

abstract class AbstractCodecs {
    public static final String DEFAULT_CHARSET = "UTF-8";

    public static String encode(String value) {
        return value;
    }
}
