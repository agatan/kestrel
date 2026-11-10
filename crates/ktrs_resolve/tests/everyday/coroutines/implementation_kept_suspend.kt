// `suspend` was removed from the interface method; the implementation still has it.
package gateways

interface PaymentGateway {
    fun charge(amountCents: Long): Boolean
}

class HttpPaymentGateway : PaymentGateway {
    override suspend fun charge(amountCents: Long): Boolean = amountCents > 0
}
