// Valid: lateinit on non-null reference types, also at top level, with an isInitialized check.
package services

class Clock {
    fun now(): Long = 0
}

lateinit var globalClock: Clock

class ReportService {
    lateinit var clock: Clock
    private lateinit var names: MutableList<String>

    fun timestamp(): Long = if (::clock.isInitialized) clock.now() else globalClock.now()

    fun add(name: String) {
        if (!this::names.isInitialized) names = mutableListOf()
        names.add(name)
    }
}
