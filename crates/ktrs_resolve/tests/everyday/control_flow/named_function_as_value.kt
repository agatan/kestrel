// A named function assigned to a variable (the JavaScript way of declaring a callback).
package events

fun register(handlers: MutableList<(String) -> Unit>) {
    val handler = fun onEvent(name: String) {
        println(name)
    }
    handlers.add(handler)
}
