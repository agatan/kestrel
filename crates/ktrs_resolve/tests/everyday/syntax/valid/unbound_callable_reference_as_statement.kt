// Valid, with a warning: a reference to a member on a type, written as a statement, is unused.
package refs

class Item(val name: String)

fun names(items: List<Item>): List<String> {
    Item::name
    return items.map(Item::name)
}
