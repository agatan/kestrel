// Valid look-alike: the object delegates to another object, and the inherited invoke is called through super.invoke().
interface Clock {
    fun now(): Long
}

object FixedClock : Clock {
    override fun now(): Long = 0
}

object SystemClock : Clock by FixedClock

open class Task {
    operator fun invoke() {}
}

class Retry : Task() {
    fun run() {
        super.invoke()
        this()
    }
}
