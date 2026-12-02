// Valid: `when` statements over enums and sealed types that use `else`, or cover everything.
package logging

enum class Level { DEBUG, INFO, WARN, ERROR }

sealed interface Event
class Started(val at: Long) : Event
class Stopped(val at: Long) : Event

fun log(level: Level, event: Event?, sink: MutableList<String>) {
    when (level) {
        Level.DEBUG -> sink.add("d")
        Level.ERROR -> sink.add("e")
        else -> {}
    }
    when (level) {
        Level.DEBUG, Level.INFO -> sink.add("low")
        Level.WARN, Level.ERROR -> sink.add("high")
    }
    when (event) {
        is Started -> sink.add("started ${event.at}")
        is Stopped -> sink.add("stopped ${event.at}")
        null -> sink.add("nothing")
    }
    if (event != null) {
        when (event) {
            is Started -> Unit
            is Stopped -> return
        }
    }
    val text = when (level) {
        Level.DEBUG -> "debug"
        else -> level.name.lowercase()
    }
    sink.add(text)
}
