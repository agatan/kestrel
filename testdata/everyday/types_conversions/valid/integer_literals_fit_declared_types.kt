// Valid: integer literals adapt to Long, Short and Byte; explicit conversions elsewhere.
package numbers

val timeoutMillis: Long = 30_000
val port: Short = 8080
val flags: Byte = 0x7f
val ratio: Double = 1.0
val scale: Float = 1f

fun kilobytes(bytes: Long): Int = (bytes / 1024).toInt()

fun widen(count: Int): Long = count.toLong() + 1

fun mixed(count: Int, total: Long): Boolean = count < total && total + count > 0
