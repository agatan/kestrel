// The override returns a nullable type where the base promises non-null.
package lookup

interface NameLookup {
    fun nameOf(id: Long): String
}

class MapLookup(private val names: Map<Long, String>) : NameLookup {
    override fun nameOf(id: Long): String? = names[id]
}
