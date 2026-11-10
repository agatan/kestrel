// The generic base class is extended without type arguments.
package repositories

abstract class Repository<T> {
    abstract fun all(): List<T>
}

class NameRepository : Repository() {
    override fun all(): List<String> = listOf("a")
}
