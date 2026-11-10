// A `var` cannot be overridden by a `val`.
package settings

interface Configurable {
    var timeoutSeconds: Int
}

class FixedConfig : Configurable {
    override val timeoutSeconds: Int = 30
}
