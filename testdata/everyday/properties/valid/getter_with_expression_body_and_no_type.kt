// Valid look-alike: the getter has an expression body, or the property declares its type.
class Cart(private val prices: List<Int>) {
    val total get() = prices.sum()

    val count: Int get() {
        return prices.size
    }
}
