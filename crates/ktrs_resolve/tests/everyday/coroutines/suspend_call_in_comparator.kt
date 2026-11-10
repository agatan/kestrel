// A Comparator is a Java interface; its lambda cannot suspend.
package ranking

suspend fun score(name: String): Int = name.length

suspend fun ranked(names: List<String>): List<String> = names.sortedWith(Comparator { a, b -> score(a) - score(b) })
