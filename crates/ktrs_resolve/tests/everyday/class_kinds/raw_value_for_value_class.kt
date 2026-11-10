// The parameter was changed from Long to the wrapper type; a caller passes the raw number.
package orders

@JvmInline
value class OrderId(val value: Long)

class OrderService {
    fun cancel(id: OrderId): Boolean = id.value > 0
}

fun cancelFirst(service: OrderService): Boolean = service.cancel(1L)
