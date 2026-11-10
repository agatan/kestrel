// A helper was pasted twice with the same signature.
package text

fun normalize(input: String): String = input.trim().lowercase()

fun slug(input: String): String = normalize(input).replace(' ', '-')

fun normalize(input: String): String = input.trim()
