// Valid: the element of `in`, `contains` and `get` is a subtype of the collection's element type,
// which is an input type of the call (`@OnlyInputTypes` is satisfied).
package lookup

fun hasAdmin(names: List<CharSequence>, admin: String): Boolean = admin in names

fun hasKey(scores: Map<Any, Int>, key: String): Boolean = scores.containsKey(key) && scores[key] != null

fun anyMissing(values: List<String?>): Boolean = null in values

fun inRange(age: Int): Boolean = age in 0..17 || listOf(1L, 2L).contains(3L)
