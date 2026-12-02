// Valid: lambdas assigned, returned and defaulted where a `fun interface` is expected (no constructor call).
package handlers

fun interface Validator {
    fun validate(input: String): Boolean
}

fun interface Mapper<T, R> {
    fun map(value: T): R
}

val notBlank: Validator = { it.isNotBlank() }

class Form(val validator: Validator = { true })

fun lengthMapper(): Mapper<String, Int> = { it.length }

fun pick(strict: Boolean): Validator {
    if (strict) {
        return { it.length > 3 }
    }
    var fallback: Validator? = null
    fallback = { it.isNotEmpty() }
    return fallback
}
