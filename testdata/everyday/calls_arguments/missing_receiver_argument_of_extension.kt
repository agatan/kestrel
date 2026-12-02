// The extension needs an argument; it is used like a property.
package money

fun Long.toCurrency(code: String): String = "${this / 100}.${(this % 100).toString().padStart(2, '0')} $code"

fun price(cents: Long): String = cents.toCurrency()
