// Inside the builder the element type is already known to be Invoice, and the element is then
// used as the receiver of an extension declared for another type.
class Invoice
class Receipt

fun Receipt.print() {}

class Batch<T> {
    private val items = mutableListOf<T>()
    fun put(item: T) { items.add(item) }
    fun last(): T = items.last()
}

fun <T> batch(fill: Batch<T>.() -> Unit): Batch<T> = Batch<T>().apply(fill)

fun collect() {
    batch {
        put(Invoice())
        last().print()
    }
}
