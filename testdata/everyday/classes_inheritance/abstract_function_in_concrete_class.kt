// An abstract member was added to a class that is not abstract.
package payments

class PaymentProvider(val name: String) {
    abstract fun charge(amountCents: Long): Boolean
}
