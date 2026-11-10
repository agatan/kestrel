// Valid: a typealias and fully qualified names instead of imports.
package handlers

typealias Handler = (String) -> Boolean

class Registry {
    private val handlers = java.util.concurrent.ConcurrentHashMap<String, Handler>()

    fun register(name: String, handler: Handler) {
        handlers[name] = handler
    }

    fun dispatch(name: String, payload: String): Boolean = handlers[name]?.invoke(payload) ?: false

    fun startedAt(): java.time.Instant = java.time.Instant.EPOCH
}
