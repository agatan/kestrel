// The declared type of a destructuring entry is not the type of its component.
package inventory

data class Item(val name: String, val quantity: Int)

fun describe(item: Item): String {
    val (name: String, quantity: String) = item
    return "$quantity x $name"
}
