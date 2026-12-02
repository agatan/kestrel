// Valid: `Repository<*, Record<*>>` satisfies `R : Record<K>` because the star projection of `K` makes the bound `Record<*>`.
package storage

open class Record<K : Any>(val key: K)

abstract class Repository<K : Any, out R : Record<K>> {
    abstract fun all(): List<R>
}

class Cache(private val repository: Repository<*, Record<*>>) {
    fun keys(): List<Any> = repository.all().map { it.key }
}

class Snapshot<out Item : Record<*>>(val source: Repository<*, Item>) {
    fun size(): Int = source.all().size
}

fun count(repositories: List<Repository<*, Record<*>>>): Int = repositories.sumOf { it.all().size }
