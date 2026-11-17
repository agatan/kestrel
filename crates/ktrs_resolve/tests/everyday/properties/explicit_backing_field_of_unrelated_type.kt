// The explicit backing field is a MutableSet while the property is exposed as a List: the field type must be a subtype.
package shop

class Cart {
    val items: List<String>
        field = mutableSetOf<String>()

    fun add(item: String) {
        items.add(item)
    }
}
