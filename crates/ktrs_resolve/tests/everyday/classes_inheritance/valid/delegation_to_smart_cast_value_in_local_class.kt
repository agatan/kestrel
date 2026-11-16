// A local class and an object expression delegate to a value whose type is only known by a smart
// cast (`if (sink !is Sink) return`): the smart cast holds in the delegate expressions.
interface Sink {
    fun write(line: String)
}

fun log(target: Any?, lines: List<String>) {
    if (target !is Sink) return
    class Prefixed : Sink by target
    val counting = object : Sink by target {
        var count = 0
    }
    lines.forEach { Prefixed().write(it); counting.write(it) }
}
