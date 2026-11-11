// `val` is written in front of the loop variable, as in other languages.
package report

fun total(prices: List<Int>): Int {
    var sum = 0
    for (val price in prices) {
        sum += price
    }
    return sum
}
