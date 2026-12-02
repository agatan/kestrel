// The field became an enum; a comparison with its old string form remains.
package payments

enum class Currency { EUR, USD, JPY }

data class Money(val amount: Long, val currency: Currency)

fun isEuro(money: Money): Boolean = money.currency == "EUR"
