// An interface has no constructor.
package clocks

interface Clock {
    fun now(): Long
}

fun systemClock(): Clock = Clock()
