// Valid: abstract properties, interface properties with getters, overrides with initializers.
package plugins

interface Plugin {
    val name: String
    val priority: Int get() = 0
    val label: String get() = "$name ($priority)"
}

abstract class BasePlugin : Plugin {
    abstract val version: String
    open val enabled: Boolean = true
}

class Metrics : BasePlugin() {
    override val name = "metrics"
    override val version: String = "1.0"
    override val priority: Int get() = 10
    override var enabled: Boolean = false
}
