// Named arguments are not allowed when invoking a value of a function type.
package validation

class Validator(private val rule: (String) -> Boolean) {
    fun check(input: String): Boolean = rule(text = input)
}
