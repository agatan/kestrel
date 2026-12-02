// Also as a statement a `when` over an enum must cover all entries.
package logging

enum class Level { DEBUG, INFO, WARN, ERROR }

fun log(level: Level, message: String) {
    when (level) {
        Level.DEBUG -> println("d: $message")
        Level.INFO -> println("i: $message")
        Level.ERROR -> System.err.println("e: $message")
    }
}
