// Valid: `var` locals, compound assignments, increments, mutation through a `val` reference.
package shop.cart

class Item(val price: Long, var quantity: Int)

fun total(items: List<Item>): Long {
    var sum = 0L
    var count = 0
    val seen = mutableListOf<Item>()
    for (item in items) {
        sum += item.price * item.quantity
        count++
        item.quantity -= 1
        seen += item
    }
    val average = if (count > 0) sum / count else 0
    return sum + average + seen.size
}
