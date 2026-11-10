// A class without companion object is passed where an instance is needed.
package wiring

class Clock {
    fun now(): Long = System.currentTimeMillis()
}

class Scheduler(val clock: Clock)

fun scheduler(): Scheduler = Scheduler(Clock)
