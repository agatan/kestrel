// Valid: operators at line ends continue the expression; a parenthesized expression may break anywhere.
package addresses

fun address(street: String, city: String, zip: String?): String {
    val text = street +
        ", " + city
    val full = (text
        + " " + (zip ?: ""))
    return full
        .trim()
        .ifEmpty { "unknown" }
}
