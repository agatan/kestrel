// `delete` was added to the interface; one implementation was not updated.
package repositories

interface Repository {
    fun save(id: Long, value: String)
    fun find(id: Long): String?
    fun delete(id: Long)
}

class InMemoryRepository : Repository {
    private val values = HashMap<Long, String>()
    override fun save(id: Long, value: String) { values[id] = value }
    override fun find(id: Long): String? = values[id]
}
