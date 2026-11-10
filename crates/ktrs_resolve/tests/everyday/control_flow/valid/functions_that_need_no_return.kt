// Valid: Unit functions, Nothing-typed ends, exhaustive `when` returning in every branch, endless loops.
package ending

import kotlin.system.exitProcess

enum class Level { LOW, HIGH }

sealed interface Outcome
object Ok : Outcome
class Failed(val reason: String) : Outcome

fun log(message: String) {
    if (message.isEmpty()) return
    println(message)
}

fun weight(level: Level): Int {
    when (level) {
        Level.LOW -> return 1
        Level.HIGH -> return 10
    }
}

fun describe(outcome: Outcome): String {
    return when (outcome) {
        Ok -> "ok"
        is Failed -> outcome.reason
    }
}

fun fail(message: String): Nothing = throw IllegalStateException(message)

fun parse(text: String): Int {
    if (text.isNotEmpty()) return text.toInt()
    fail("empty")
}

fun stop(code: Int): Int {
    exitProcess(code)
}

fun serve(queue: ArrayDeque<String>): String {
    while (true) {
        val next = queue.removeFirstOrNull() ?: continue
        if (next == "quit") return next
    }
}

fun guarded(value: Int?): Int {
    try {
        return value ?: throw IllegalArgumentException("null")
    } finally {
        println("checked")
    }
}

fun either(flag: Boolean): Int {
    if (flag) {
        return 1
    } else {
        error("not supported")
    }
}
