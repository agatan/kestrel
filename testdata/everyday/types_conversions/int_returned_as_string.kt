// The return type was changed to String, the body still returns the number.
package shop.orders

class OrderNumbers {
    private var last = 1000

    fun next(): String {
        last += 1
        return last
    }
}
