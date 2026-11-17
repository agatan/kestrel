// Logs the runtime class of a generic value; `T` can be null, so `value::class` needs a non-null type.
fun <T> describe(value: T): String = "${value::class.simpleName}: $value"

fun main() {
    println(describe(42))
    println(describe("text"))
}
