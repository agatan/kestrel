// Mistake: a generic helper is called by a name that does not exist (it was renamed); its lambda returns early with a bare return.
package scans

fun reason(name: String): String? = if (name.length > 3) "too long" else null

inline fun <R> withScanScope(action: () -> R): R = action()

fun check(name: String) {
    val outcome = withScope<Unit?> {
        if (name.isEmpty()) return@withScope
        reason(name)?.let { println(it) }
    }
    println(outcome)
}
