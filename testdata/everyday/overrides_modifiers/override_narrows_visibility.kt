// A public member is overridden as private.
package plugins

interface Plugin {
    fun activate()
}

class MetricsPlugin : Plugin {
    private override fun activate() {
        println("metrics on")
    }
}
