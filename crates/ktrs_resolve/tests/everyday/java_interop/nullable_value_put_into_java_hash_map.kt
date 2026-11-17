// A title that may be missing is stored in a java.util.HashMap made with explicit type arguments; its `put` takes a non-null `String`.
package catalog

import java.util.HashMap

class TitleCache {
    private val titles = HashMap<String, String>()

    fun remember(id: String, title: String?) {
        titles.put(id, title)
    }

    fun titleOf(id: String): String = titles[id] ?: "untitled"
}
