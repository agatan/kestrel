// The arguments are in the wrong order.
package inventory

class Warehouse {
    private val stock = HashMap<String, Int>()

    fun reserve(sku: String, quantity: Int) {
        stock[sku] = (stock[sku] ?: 0) - quantity
    }
}

fun reserveDefaults(warehouse: Warehouse) {
    warehouse.reserve(2, "bolt-m4")
}
