// The `+` at the start of the line begins a new statement instead of continuing the concatenation.
package addresses

fun address(street: String, city: String): String {
    val text = street
        + ", " + city
    return text
}
