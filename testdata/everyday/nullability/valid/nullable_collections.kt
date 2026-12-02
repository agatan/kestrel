// Valid: orEmpty, filterNotNull, mapNotNull, safe iteration.
package orders

class Order(val id: Long, val notes: List<String?>?)

fun allNotes(orders: List<Order?>): List<String> =
    orders.filterNotNull().flatMap { it.notes.orEmpty() }.mapNotNull { it?.trim() }

fun printNotes(order: Order) {
    for (note in order.notes ?: emptyList()) {
        println(note ?: "-")
    }
    order.notes?.forEach { println(it.orEmpty()) }
}
