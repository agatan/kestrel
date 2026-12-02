// A lambda passed through an `if` expression declares one parameter more than the callback takes.
package everyday.lambdas

fun filterNames(names: List<String>, keep: (String) -> Boolean): List<String> = names.filter(keep)

fun shortOrAll(names: List<String>, onlyShort: Boolean): List<String> =
    filterNames(names, if (onlyShort) { name, limit -> name.length < 4 } else { _ -> true })
