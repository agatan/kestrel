// `continue` inside a callback that is not a loop body.
package listeners

class Emitter {
    private val listeners = mutableListOf<(String) -> Unit>()
    fun on(listener: (String) -> Unit) { listeners.add(listener) }
}

fun register(emitter: Emitter) {
    emitter.on { message ->
        if (message.isBlank()) continue
        println(message)
    }
}
