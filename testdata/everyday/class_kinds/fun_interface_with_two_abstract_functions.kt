// A `fun interface` gets a second abstract function, so it is no longer a functional interface.
package validation

fun interface Validator {
    fun validate(input: String): Boolean
    fun message(): String
}

val notBlank = Validator { it.isNotBlank() }
