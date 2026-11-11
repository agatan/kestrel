// A sealed class is instantiated directly instead of one of its subclasses.
package payments

sealed class Payment(val amount: Long) {
    class Card(amount: Long, val last4: String) : Payment(amount)
    class Cash(amount: Long) : Payment(amount)
}

fun refund(original: Payment): Payment = Payment(-original.amount)
