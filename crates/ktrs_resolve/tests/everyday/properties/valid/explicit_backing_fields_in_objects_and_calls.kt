// Explicit backing fields (stable since 2.4) read where their smart cast is easy to lose: in an
// anonymous object and an enum entry body (declared below their use), as the target of a call
// (`onEvent(...)` invokes the field's function type) and through a smart cast to an interface.
interface Named {
    val events: List<String>
}

open class EventLog {
    val events: List<String>
        field = mutableListOf<String>()

    val onEvent: (String) -> Any
        field: (String) -> Boolean = { events.add(it) }

    fun record(name: String) {
        if (onEvent(name)) println("recorded $name")
    }

    fun merge(other: EventLog?) {
        if (other is Named) other.events.clear()
    }

    fun bumped(): Int = counter().bump()

    private fun counter() = object {
        fun bump(): Int = count.inc()
        val count: Any
            field: Int = events.size
    }
}

enum class Level {
    HIGH {
        override fun describe(): String = label.uppercase()
        val label: CharSequence
            field: String = "high"
    };

    abstract fun describe(): String
}

fun main() {
    val log = EventLog()
    log.record("start")
    log.merge(null)
    println(log.bumped())
    println(Level.HIGH.describe())
}
