// `length` is a property in Kotlin, not a method.
package validation

fun isValidName(name: String): Boolean {
    return name.length() in 1..64
}
