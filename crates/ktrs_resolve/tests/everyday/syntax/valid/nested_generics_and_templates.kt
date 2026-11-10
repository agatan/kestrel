// Valid: `>>` closing nested type arguments, quotes inside a template expression.
package grouping

fun index(names: List<String>): Map<Char, List<Pair<Int, String>>> =
    names.withIndex().groupBy({ it.value.first() }, { it.index to it.value })

fun show(index: Map<String, List<String>>): String =
    "first=${index["a"]?.firstOrNull() ?: "none"} size=${index.size} price=$9"
