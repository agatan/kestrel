// A typo in a property name.
package shop.orders

data class Order(val id: Long, val quantity: Int, val unitPrice: Long)

fun total(order: Order): Long = order.quantity * order.unitPirce
