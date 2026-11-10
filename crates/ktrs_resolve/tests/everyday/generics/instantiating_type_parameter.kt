// A type parameter cannot be instantiated.
package factories

class Pool<T> {
    private val free = ArrayDeque<T>()

    fun acquire(): T = free.removeFirstOrNull() ?: T()
}
