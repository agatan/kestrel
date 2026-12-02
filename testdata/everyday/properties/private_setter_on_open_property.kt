// An open property whose setter is made private: subclasses could not override it consistently.
package inventory

open class Stock {
    open var quantity: Int = 0
        private set

    fun receive(amount: Int) {
        quantity += amount
    }
}

class Warehouse : Stock()
