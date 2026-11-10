// The result of the `try` is computed but never returned.
package ratios

fun ratio(a: Int, b: Int): Int {
    try {
        a / b
    } catch (e: ArithmeticException) {
        0
    }
}
