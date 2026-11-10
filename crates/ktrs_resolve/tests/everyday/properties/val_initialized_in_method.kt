// The property is assigned in a method instead of at construction.
package engines

class Engine {
    val cylinders: Int

    fun configure(count: Int) {
        cylinders = count
    }
}
