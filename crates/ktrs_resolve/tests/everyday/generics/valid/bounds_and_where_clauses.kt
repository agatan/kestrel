// Valid: upper bounds, a `where` clause, a recursive bound.
package sorting

class SortedBag<T : Comparable<T>> {
    private val items = mutableListOf<T>()
    fun add(item: T): SortedBag<T> {
        items.add(item)
        items.sort()
        return this
    }
    fun first(): T? = items.firstOrNull()
}

class Task(val title: String, val priority: Int) : Comparable<Task> {
    override fun compareTo(other: Task): Int = priority.compareTo(other.priority)
}

fun <T> describe(item: T): String where T : CharSequence, T : Comparable<T> = "${item.length}"

fun <T : Comparable<T>> largest(first: T, second: T): T = if (first > second) first else second

val tasks = SortedBag<Task>().add(Task("a", 1))
val text = describe("abc") + largest(1, 2) + largest("a", "b")
