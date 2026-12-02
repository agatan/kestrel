// The class was turned into an object; a call with parentheses remains.
package clocks

object SystemClock {
    fun now(): Long = System.currentTimeMillis()
}

fun elapsed(since: Long): Long = SystemClock().now() - since
