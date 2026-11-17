// A private helper of a covariant class takes `T` (an `in` position): it is private to `this`,
// so calling it on another instance of the class is an error.
class Box<out T>(private val items: List<T>) {
    private fun contains(item: T): Boolean = items.contains(item)

    fun sharesFirstItemWith(other: Box<@UnsafeVariance T>): Boolean {
        val first = items.firstOrNull() ?: return false
        return other.contains(first)
    }
}

fun main() {
    println(Box(listOf(1, 2)).sharesFirstItemWith(Box(listOf(1))))
}
