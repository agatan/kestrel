// A parameter was removed from `charge`; a caller still passes it.
package billing

class PaymentGateway {
    fun charge(customerId: Long, amountCents: Long): Boolean = amountCents > 0
}

fun renew(gateway: PaymentGateway, customerId: Long): Boolean = gateway.charge(customerId, 999, "EUR")
