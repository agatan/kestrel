// A deferred `val` gets a second value.
package pricing

fun discount(total: Long, vip: Boolean): Long {
    val rate: Int
    rate = if (total > 10_000) 10 else 0
    if (vip) {
        rate = 15
    }
    return total * rate / 100
}
