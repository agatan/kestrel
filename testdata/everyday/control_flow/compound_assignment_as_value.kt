// A compound assignment used as the value of an expression.
package totals

class Totals {
    var sum = 0

    fun add(amount: Int): Int {
        return sum += amount
    }
}
