// `save` no longer returns the entity; a caller still uses its result.
package persistence

class Entity(val id: Long, val name: String)

class Repository {
    private val entities = mutableListOf<Entity>()

    fun save(entity: Entity) {
        entities.add(entity)
    }
}

fun create(repository: Repository, name: String): Long = repository.save(Entity(1, name)).id
