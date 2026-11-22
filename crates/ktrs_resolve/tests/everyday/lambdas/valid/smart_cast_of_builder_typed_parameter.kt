// Valid: a lambda parameter whose type is still being inferred by the enclosing builder is smart cast after `is` / `as`.
package shop.events

class Collector<T> {
    fun emit(value: T): Boolean = true
}

fun <S> collect(block: Collector<S>.() -> Unit): S = TODO()

interface Event<P> {
    val payload: P
}

interface Refund<P> : Event<P> {
    val reason: P
}

fun <X> withEach(first: X, collector: Collector<in X>, action: (X) -> Unit) {
    action(first)
}

fun describe(event: Event<String>) {
    collect {
        withEach(event, this) {
            if (it is Refund<String>) println(it.reason.length)
            (it as Refund).reason.length
            println(it.reason.length + it.payload.length)
        }
    }
}

fun main() {
    println("events")
}
