// The callback is an ordinary lambda, not a coroutine.
package timers

suspend fun delay(millis: Long) {}

class Timer {
    private val tasks = mutableListOf<() -> Unit>()
    fun schedule(task: () -> Unit) { tasks.add(task) }
}

suspend fun remindLater(timer: Timer) {
    timer.schedule {
        delay(1_000)
        println("reminder")
    }
}
