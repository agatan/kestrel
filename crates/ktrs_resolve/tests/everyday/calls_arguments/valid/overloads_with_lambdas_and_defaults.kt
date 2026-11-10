// Valid: overloads distinguished by lambda arity, by default parameters and by receiver.
package events

class Bus {
    fun on(name: String, handler: (String) -> Unit) {}
    fun on(name: String, handler: (String, Int) -> Unit) {}
    fun emit(name: String, count: Int = 1) {}
    fun emit(name: String, payload: String, count: Int = 1) {}
    fun close() {}
}

fun Bus.close(force: Boolean) {}

fun String.times(count: Int): String = repeat(count)

fun wire(bus: Bus) {
    bus.on("a") { text -> println(text) }
    bus.on("b") { text, count -> println(text + count) }
    bus.on("c", ::println)
    bus.emit("a")
    bus.emit("a", 2)
    bus.emit("a", "payload")
    bus.emit("a", "payload", 3)
    bus.emit(name = "a", count = 4)
    bus.close()
    bus.close(true)
    println("ab".times(2) + maxOf(1, 2) + maxOf(1.0, 2.0) + maxOf("a", "b") + listOf(1).plus(2) + listOf(1).plus(listOf(2)))
}
