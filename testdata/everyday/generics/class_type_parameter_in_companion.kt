// The type parameter of the class does not exist in its companion object.
package boxes

class Box<T>(val value: T) {
    companion object {
        fun empty(): Box<T>? = null
    }
}
