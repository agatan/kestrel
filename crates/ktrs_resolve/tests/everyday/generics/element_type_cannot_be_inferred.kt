// Nothing tells the compiler the element type of the empty list.
package collectors

class Collector {
    val errors = mutableListOf()

    fun fail(message: String) {
        errors.add(message)
    }
}
