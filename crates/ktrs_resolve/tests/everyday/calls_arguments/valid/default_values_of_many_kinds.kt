// Valid: default values that need the parameter type to be typed (literals, null, lambdas, generic calls, references).
package defaults

class Options<T>(
    val items: List<T> = emptyList(),
    val limit: Long = 100,
    val ratio: Double = 0.5,
    val label: String? = null,
    val onEach: (T) -> Unit = {},
    val comparator: Comparator<in T>? = null,
    val tags: Set<String> = setOf(),
    val retries: Short = 3,
) {
    constructor(single: T, limit: Long = 1) : this(listOf(single), limit)
}

fun <T : Any> pick(candidates: List<T>, fallback: T? = null, predicate: (T) -> Boolean = { true }): T? =
    candidates.firstOrNull(predicate) ?: fallback

fun render(value: Any?, prefix: CharSequence = "", transform: (Any?) -> String = Any?::toString, width: Int = prefix.length + 8): String {
    fun pad(text: String, size: Int = width, fill: Char = ' '): String = text.padStart(size, fill)
    return pad(prefix.toString() + transform(value))
}

fun usage(): String {
    val options = Options<String>(limit = 5)
    val single = Options("one")
    return render(pick(options.items + single.items)) + render(1, "#", width = 4)
}
