// An unchecked cast of a star-projected value to the same class with the caller's type argument:
// afterwards its members have the cast type's member types (`T?`, not the captured star).
class Cell<T : Any>(val value: T?) {
    fun absorb(other: Cell<*>): T? {
        @Suppress("UNCHECKED_CAST")
        other as Cell<T>
        return pick(other.value)
    }

    fun pick(candidate: T?): T? = candidate ?: value
}

fun main() {
    val a = Cell("a")
    val b: Cell<*> = Cell("b")
    println(a.absorb(b))
}
