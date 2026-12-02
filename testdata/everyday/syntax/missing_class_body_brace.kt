// The opening brace of the class body is missing.
package todo

class TodoList
    private val items = mutableListOf<String>()

    fun add(item: String) {
        items.add(item)
    }
}
