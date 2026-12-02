// Valid: `if`, `when` and `try` used as expressions instead of a ternary.
package pricing

fun shippingFee(orderTotal: Long, express: Boolean): Long {
    val base = if (orderTotal > 5_000) 0L else 500L
    val extra = when {
        express -> 800L
        else -> 0L
    }
    val discount = try { orderTotal / 100 } catch (e: ArithmeticException) { 0L } finally { }
    return base + extra - discount
}
