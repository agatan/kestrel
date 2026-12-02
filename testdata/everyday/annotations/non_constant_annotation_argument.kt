// Annotation arguments must be compile-time constants.
package scheduling

annotation class Every(val seconds: Long)

fun defaultInterval(): Long = 60

class Jobs {
    @Every(defaultInterval())
    fun cleanup() {}
}
