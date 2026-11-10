// A Pair is passed where the function expects the Map itself.
package headers

fun render(headers: Map<String, String>): String = headers.entries.joinToString("\n") { "${it.key}: ${it.value}" }

fun defaults(): String = render("Accept" to "application/json")
