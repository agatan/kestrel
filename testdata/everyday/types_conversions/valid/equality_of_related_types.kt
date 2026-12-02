// Valid: equality between a type and its supertype, nullable and non-null, enum entries.
package payments

enum class Currency { EUR, USD }

interface Asset
data class Money(val amount: Long, val currency: Currency) : Asset

fun same(asset: Asset, money: Money?, amount: Long?): Boolean =
    asset == money && money?.amount == amount && money?.currency == Currency.EUR && amount != null
