// Mistake: a property without a declared type whose getter has a block body.
class Cart(private val prices: List<Int>) {
    val total get() {
        return prices.sum()
    }
}
