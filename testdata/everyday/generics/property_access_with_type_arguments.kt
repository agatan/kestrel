// Type arguments written on an extension property, as if it were a generic function.
val <T> List<T>.secondOrNull: T? get() = if (size > 1) this[1] else null

fun main() {
    val names = listOf("a", "b", "c")
    println(names.secondOrNull<String>)
}
