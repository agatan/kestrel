// The closing brace of `total` was deleted together with a removed line.
package shop.cart

data class Line(val sku: String, val quantity: Int, val unitPrice: Long)

class Cart(private val lines: List<Line>) {
    fun total(): Long {
        var sum = 0L
        for (line in lines) {
            sum += line.quantity * line.unitPrice
        }
        return sum

    fun isEmpty(): Boolean = lines.isEmpty()
}
