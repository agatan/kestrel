// Mistake: modifiers of types put where they do not apply (`suspend` twice, on a nullable function type, a projection on `*`).
class Scheduler {
    fun twice(task: suspend suspend () -> Unit) {}

    fun optional(task: suspend (() -> Unit)?) {}

    fun plain(count: suspend Int) {}

    fun any(items: List<in *>, pairs: Map<out *, String>) {}

    fun repeated(items: List<out out String>) {}
}
