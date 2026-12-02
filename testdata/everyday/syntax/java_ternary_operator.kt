// The ternary operator does not exist in Kotlin.
package pricing

fun shippingFee(orderTotal: Long, express: Boolean): Long {
    val base = orderTotal > 5_000 ? 0L : 500L
    return if (express) base + 800 else base
}
