// `toString` is declared without `override`.
package money

class Money(val cents: Long, val currency: String) {
    fun toString(): String = "${cents / 100}.${cents % 100} $currency"
}
