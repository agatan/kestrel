// The predicate of `filter` must return a Boolean.
package filtering

fun nonEmpty(names: List<String>): List<String> = names.filter { it.length }
