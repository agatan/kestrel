// Valid: suspend members overridden by suspend members; regular ones by regular ones.
package gateways

interface PaymentGateway {
    suspend fun charge(amountCents: Long): Boolean
    fun name(): String
    suspend fun refund(amountCents: Long): Boolean = false
}

abstract class BaseGateway : PaymentGateway {
    override fun name(): String = "base"
    protected abstract suspend fun post(path: String): Int
}

class HttpPaymentGateway : BaseGateway() {
    override suspend fun charge(amountCents: Long): Boolean = post("/charge") == 200
    override suspend fun post(path: String): Int = 200
    override suspend fun refund(amountCents: Long): Boolean = super.refund(amountCents) || charge(-amountCents)
}
