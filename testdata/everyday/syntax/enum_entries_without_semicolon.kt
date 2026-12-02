// A member was added to an enum without the semicolon that ends the entries.
package orders

enum class OrderState {
    NEW,
    PAID,
    SHIPPED

    fun isFinal(): Boolean = this == SHIPPED
}
