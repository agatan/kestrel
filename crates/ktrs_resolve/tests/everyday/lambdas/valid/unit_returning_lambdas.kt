// Valid: a lambda whose last statement has a value where Unit is expected; `return@` forms.
package counters

class Emitter {
    private val listeners = mutableListOf<(String) -> Unit>()
    fun on(listener: (String) -> Unit) { listeners.add(listener) }
}

fun register(emitter: Emitter, seen: MutableList<String>) {
    emitter.on { seen.add(it) }
    emitter.on { message -> if (message.isBlank()) return@on; seen.add(message) }
    emitter.on(fun(message: String) { if (message.isEmpty()) return; seen.add(message) })
    emitter.on(seen::plusAssign)
}
