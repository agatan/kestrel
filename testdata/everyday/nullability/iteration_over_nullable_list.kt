// A nullable list is iterated directly.
package orders

class Order(val id: Long, val notes: List<String>?)

fun printNotes(order: Order) {
    for (note in order.notes) {
        println(note)
    }
}
