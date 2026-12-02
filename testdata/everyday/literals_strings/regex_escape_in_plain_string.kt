// `\d` is not a string escape: use a raw string or double the backslash.
package validation

val zipCode = Regex("^\d{5}$")

fun isZip(text: String): Boolean = zipCode.matches(text)
