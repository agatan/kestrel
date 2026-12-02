// A nullable `var` assigned an `if` whose branches are both non-null: after the assignment the
// variable is smart cast to the branches' type, although the `if` itself is typed as `T?`.
class Merger<T>(private val combine: (T, T) -> T) {
    fun mergeInto(store: MutableMap<String, T>, key: String, incoming: T?) {
        if (incoming != null) {
            var current: T? = store[key]
            current = if (current == null) incoming else combine(current, incoming)
            store[key] = current
        }
    }
}

fun normalize(input: String?): Int {
    var text: String? = input
    text = when {
        text == null -> "<none>"
        text.isBlank() -> "<blank>"
        else -> text.trim()
    }
    return text.length
}

fun main() {
    val store = mutableMapOf("a" to 1)
    Merger<Int> { x, y -> x + y }.mergeInto(store, "a", 2)
    println(store)
    println(normalize(" x "))
}
