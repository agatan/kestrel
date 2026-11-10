// A covariant type parameter is used as a parameter type.
package queues

interface Source<out T> {
    fun next(): T
    fun push(item: T)
}
