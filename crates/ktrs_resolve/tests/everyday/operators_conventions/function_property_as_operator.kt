// `plus` is declared as a property of a function type instead of an `operator fun`, then used as `+`.
class Money(val cents: Long) {
    val plus: (Money) -> Money = { other -> Money(cents + other.cents) }
}

fun total(prices: List<Money>): Money {
    var sum = Money(0)
    for (p in prices) {
        sum = sum + p
    }
    return sum
}
