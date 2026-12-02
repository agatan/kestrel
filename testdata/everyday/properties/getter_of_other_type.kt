// The getter declares another return type than its property.
package pricing

class Price(private val cents: Long) {
    val amount: Double
        get(): Long = cents / 100
}
