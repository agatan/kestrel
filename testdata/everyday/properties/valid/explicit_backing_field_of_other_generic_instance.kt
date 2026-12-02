// An explicit backing field (stable since 2.4) read through another instance of the generic class:
// inside the class the property is smart cast to the field type with the instance's type
// arguments (`other.items` is a `MutableList<T>`).
class Bag<T>(first: T) {
    val items: List<T>
        field = mutableListOf(first)

    fun absorb(other: Bag<T>) {
        items.addAll(other.items)
        other.items.clear()
    }

    fun <R> mapInto(target: Bag<R>, transform: (T) -> R) {
        target.items.addAll(items.map(transform))
    }
}

fun main() {
    val a = Bag(1)
    a.absorb(Bag(2))
    val b = Bag("x")
    a.mapInto(b) { it.toString() }
    println(a.items + b.items)
}
