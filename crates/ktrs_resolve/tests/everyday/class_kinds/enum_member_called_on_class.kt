// The property belongs to the entries, not to the enum class itself.
package currencies

enum class Currency(val symbol: String) { EUR("€"), USD("$") }

fun defaultSymbol(): String = Currency.symbol
