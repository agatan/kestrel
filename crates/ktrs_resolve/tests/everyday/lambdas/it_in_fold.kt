// `fold` passes two arguments, so there is no implicit `it`.
package totals

fun total(prices: List<Long>): Long = prices.fold(0L) { it + 1 }
