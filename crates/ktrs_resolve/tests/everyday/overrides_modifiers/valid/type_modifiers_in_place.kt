// Valid look-alike: `suspend` on function types (nullable ones in parentheses), projections on types, star projections.
class Scheduler {
    fun once(task: suspend () -> Unit) {}

    fun optional(task: (suspend () -> Unit)?) {}

    fun receiver(task: suspend String.() -> Int) {}

    fun any(items: List<*>, pairs: Map<in String, *>) {}

    fun producers(items: MutableList<out CharSequence>, tasks: List<suspend () -> Unit>) {}
}
