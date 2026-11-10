// Valid: @JvmInline value classes with computed members, init checks and interfaces.
package ids

@JvmInline
value class OrderId(val value: Long) : Comparable<OrderId> {
    init {
        require(value > 0)
    }

    val isLegacy: Boolean get() = value < 1000

    fun next(): OrderId = OrderId(value + 1)

    override fun compareTo(other: OrderId): Int = value.compareTo(other.value)
}

@JvmInline
value class Email(private val address: String) {
    val domain: String get() = address.substringAfter('@')
}

fun cancel(id: OrderId): Boolean = id.next() > id && !id.isLegacy

val cancelled = cancel(OrderId(1L)) && Email("a@example.org").domain.isNotEmpty()
