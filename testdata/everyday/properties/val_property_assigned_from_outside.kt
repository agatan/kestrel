// A caller assigns a read-only property of another class.
package shop.orders

class Order(val id: Long, val status: String)

fun cancel(order: Order) {
    order.status = "cancelled"
}
