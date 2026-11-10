// `= { ... }` makes the body a lambda instead of a block.
package totals.cart

fun total(prices: List<Long>): Long = {
    prices.sum()
}
