// Creating an array needs the element class at run time.
package buffers

fun <T> buffer(size: Int, fill: T): Array<T> = Array<T>(size) { fill }
