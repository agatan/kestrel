// Valid: invoking function-typed values, also nullable ones and ones with receiver.
package validation

class Validator(private val rule: (String) -> Boolean, private val onError: ((String, Int) -> Unit)?) {
    fun check(input: String): Boolean {
        val ok = rule(input)
        if (!ok) onError?.invoke(input, input.length)
        return ok && rule.invoke(input)
    }
}

fun build(block: StringBuilder.(Int) -> Unit): String {
    val builder = StringBuilder()
    builder.block(1)
    block(builder, 2)
    return builder.toString()
}
