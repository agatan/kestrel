// A contravariant type parameter is used as a return type.
package sinks

interface Sink<in T> {
    fun accept(item: T)
    fun last(): T
}
