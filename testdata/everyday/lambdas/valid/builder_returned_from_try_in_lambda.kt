// A builder call is returned with `return@run` from inside `try` (also in a retry loop and in a
// `when` branch): its lambda still has the builder as receiver.
class Draft<R : Any> {
    lateinit var value: R
}

fun <R : Any> draft(fill: Draft<R>.() -> Unit): R = Draft<R>().apply(fill).value

fun load(attempts: Int): String {
    val text: String = run {
        repeat(attempts) {
            try {
                return@run draft { value = "loaded" }
            } catch (e: IllegalStateException) {
                println(e.message)
            }
        }
        "fallback"
    }
    return text
}

fun pick(kind: Int): String = run {
    when (kind) {
        0 -> try {
            return@run draft { value = "zero" }
        } finally {
            println("picked")
        }
        else -> "other"
    }
}
