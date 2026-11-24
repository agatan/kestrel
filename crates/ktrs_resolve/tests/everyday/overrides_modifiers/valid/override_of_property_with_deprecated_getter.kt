// Valid, with a warning: overriding a property whose getter is deprecated needs the
// deprecation too.
open class Settings {
    open val timeoutMillis: Long = 1000
        @Deprecated("Use timeout") get
}

class FastSettings : Settings() {
    override val timeoutMillis: Long = 100
}
