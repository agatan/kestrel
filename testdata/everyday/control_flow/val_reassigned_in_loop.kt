// The accumulator was declared with `val`.
package shop.cart

class Item(val price: Long, val quantity: Int)

fun total(items: List<Item>): Long {
    val sum = 0L
    for (item in items) {
        sum = sum + item.price * item.quantity
    }
    return sum
}
