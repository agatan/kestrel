// Valid: a `val` assigned exactly once on every path (if/else, when, try/catch with rethrow).
package pricing

fun discount(total: Long, vip: Boolean, code: String): Long {
    val rate: Int
    if (vip) {
        rate = 15
    } else if (total > 10_000) {
        rate = 10
    } else {
        rate = 0
    }
    val bonus: Int
    when (code) {
        "SPRING" -> bonus = 5
        "WINTER" -> bonus = 3
        else -> bonus = 0
    }
    val parsed: Long
    try {
        parsed = code.length.toLong()
    } catch (e: IllegalStateException) {
        throw IllegalArgumentException(e)
    }
    return total * (rate + bonus) / 100 + parsed
}
