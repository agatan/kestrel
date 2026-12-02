// `else` must be the last branch.
package shipping

fun days(country: String): Int = when (country) {
    "DE" -> 2
    else -> 7
    "FR" -> 3
}
