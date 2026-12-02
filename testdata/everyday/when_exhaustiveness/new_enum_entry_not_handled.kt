// `REFUNDED` was added to the enum; this `when` expression was not extended.
package payments

enum class PaymentState { PENDING, PAID, FAILED, REFUNDED }

fun label(state: PaymentState): String = when (state) {
    PaymentState.PENDING -> "pending"
    PaymentState.PAID -> "paid"
    PaymentState.FAILED -> "failed"
}
