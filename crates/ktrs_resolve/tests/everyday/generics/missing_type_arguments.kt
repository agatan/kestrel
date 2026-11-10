// A generic type is written without its type arguments.
package handlers

class Dispatcher {
    private val handlers: MutableMap = HashMap<String, (String) -> Unit>()

    fun register(name: String, handler: (String) -> Unit) {
        handlers[name] = handler
    }
}
