// A bound reference to a member of the implicit receiver inside a `when` branch that smart casts
// the receiver: `::handle` resolves against the smart-cast type.
interface Handler {
    fun handle(input: String): Int
}

class Upper : Handler {
    override fun handle(input: String): Int = input.uppercase().length
}

fun Any.handlerOrNull(): ((String) -> Int)? = when (this) {
    is Handler -> ::handle
    else -> null
}

fun Any.describe(): String {
    val name = when (this) {
        is Handler -> ::handle.name
        else -> "none"
    }
    return name
}

fun main() {
    println(Upper().handlerOrNull()?.invoke("ab"))
    println(Upper().describe())
}
