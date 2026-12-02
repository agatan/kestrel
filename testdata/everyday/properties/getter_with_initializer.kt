// The getter never uses the backing field, so the initializer has nowhere to go.
package stock

class Shelf(private val items: List<String>) {
    val size: Int = 0
        get() = items.size
}
