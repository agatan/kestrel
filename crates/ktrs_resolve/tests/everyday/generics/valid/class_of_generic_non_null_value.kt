// Looks like `value::class` on a type parameter, but `T : Any` makes the value non-null.
fun <T : Any> describe(value: T): String = "${value::class.simpleName}: $value"

fun <T> describeOrNull(value: T): String = value?.let { "${it::class.simpleName}: $it" } ?: "null"

fun main() {
    println(describe(42))
    println(describeOrNull<String?>(null))
}
