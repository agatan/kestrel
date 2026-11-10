// An extension function is not a member: it cannot see private properties.
package carts

class Cart {
    private val items = mutableListOf<String>()

    fun add(item: String) {
        items.add(item)
    }
}

fun Cart.isEmpty(): Boolean = items.isEmpty()
