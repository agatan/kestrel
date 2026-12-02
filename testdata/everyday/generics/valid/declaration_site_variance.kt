// Valid: `out` in return positions, `in` in parameter positions, private members exempt.
package queues

interface Source<out T> {
    fun next(): T
    fun all(): List<T>
}

interface Sink<in T> {
    fun accept(item: T)
    fun acceptAll(items: List<T>)
}

class Channel<T>(private var last: T) : Source<T>, Sink<T> {
    override fun next(): T = last
    override fun all(): List<T> = listOf(last)
    override fun accept(item: T) { last = item }
    override fun acceptAll(items: List<T>) { items.forEach(::accept) }
}

fun demo(channel: Channel<Number>) {
    val source: Source<Any> = channel
    val sink: Sink<Int> = channel
    sink.accept(1)
    println(source.next())
}
