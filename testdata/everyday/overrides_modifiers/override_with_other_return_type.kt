// The interface returns a List; the implementation was changed to return a Set.
package tags

interface TagSource {
    fun tags(): List<String>
}

class StaticTags(private val values: Set<String>) : TagSource {
    override fun tags(): Set<String> = values
}
