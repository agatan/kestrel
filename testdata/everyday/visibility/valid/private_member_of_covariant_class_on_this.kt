// Looks like a private-to-this member used on another instance, but it is only called on `this`
// and through the other instance's public API.
class Box<out T>(private val items: List<T>) {
    private fun contains(item: @UnsafeVariance T): Boolean = items.contains(item)

    fun has(item: @UnsafeVariance T): Boolean = contains(item)

    fun sharesFirstItemWith(other: Box<@UnsafeVariance T>): Boolean {
        val first = items.firstOrNull() ?: return false
        return contains(first) && other.has(first)
    }
}

fun main() {
    println(Box(listOf(1, 2)).sharesFirstItemWith(Box(listOf(1))))
}
