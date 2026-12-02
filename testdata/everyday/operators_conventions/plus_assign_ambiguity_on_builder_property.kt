// `total` is a `var` whose type has both `plus` and `plusAssign`, so `+=` is ambiguous; here the
// type is only known from the builder lambda itself.
class Money {
    operator fun plus(other: Money): Money = this
    operator fun plusAssign(other: Money) {}
}

class Ledger<T> {
    var total: T = TODO()
    fun open(initial: T) {}
}

fun <T> ledger(fill: (Ledger<T>) -> Unit): T = TODO()

fun balance() {
    ledger { book ->
        book.open(Money())
        book.total += Money()
    }
}
