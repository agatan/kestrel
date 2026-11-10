// The interface now takes a Long id; the implementation still takes an Int.
package orders

interface OrderService {
    fun cancel(orderId: Long): Boolean
}

class DefaultOrderService : OrderService {
    override fun cancel(orderId: Int): Boolean = orderId > 0
}
