// The type argument does not satisfy the bound of the class.
package sorting

class SortedBag<T : Comparable<T>> {
    private val items = mutableListOf<T>()
    fun add(item: T) {
        items.add(item)
        items.sort()
    }
}

class Task(val title: String)

val tasks = SortedBag<Task>()
