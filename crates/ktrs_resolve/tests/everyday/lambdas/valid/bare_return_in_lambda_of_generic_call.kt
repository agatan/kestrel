// Valid: a bare `return@label` in a lambda passed to a generic function whose result is inferred as `Unit?`.
package scans

class Scope(val enabled: Boolean)

inline fun <R> withScope(target: Any, action: Scope.() -> R): R = Scope(target != "").action()

fun reason(name: String): String? = if (name.length > 3) "too long" else null

fun report(message: String) = println(message)

fun check(name: Any?) {
    withScope(name ?: return) {
        val text = name as? String ?: return@withScope
        if (!enabled) return@withScope
        if (text.isEmpty()) return@withScope
        reason(text)?.let { r ->
            report(r)
        }
    }
    val explicit = withScope<Unit?>(name) {
        if (!enabled) return@withScope
        reason("x")?.let { report(it) }
    }
    println(explicit)
}
