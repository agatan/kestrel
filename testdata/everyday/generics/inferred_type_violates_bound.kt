// The element type does not implement Comparable, as the function requires.
package ranking

class Player(val name: String, val score: Int)

fun <T : Comparable<T>> top(items: List<T>): T = items.max()

val best = top(listOf(Player("a", 1), Player("b", 2)))
