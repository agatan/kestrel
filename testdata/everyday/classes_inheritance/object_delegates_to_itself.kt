// Mistake: an object implements its interface by delegation to itself, and super is called like a function.
interface Clock {
    fun now(): Long
}

object SystemClock : Clock by SystemClock

open class Task {
    operator fun invoke() {}
}

class Retry : Task() {
    fun run() {
        super()
    }
}
