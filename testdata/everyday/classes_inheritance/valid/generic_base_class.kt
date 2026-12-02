// Valid: a generic base class and interface with concrete and generic subclasses.
package repositories

interface Repository<ID, T> {
    fun save(id: ID, value: T)
    fun find(id: ID): T?
}

abstract class MapRepository<ID, T> : Repository<ID, T> {
    protected val values = HashMap<ID, T>()
    override fun save(id: ID, value: T) { values[id] = value }
    override fun find(id: ID): T? = values[id]
}

class NameRepository : MapRepository<Long, String>() {
    fun longest(): String? = values.values.maxByOrNull { it.length }
}

class CachedRepository<T : Any>(private val source: Repository<String, T>) : MapRepository<String, T>() {
    override fun find(id: String): T? = super.find(id) ?: source.find(id)?.also { save(id, it) }
}
