// Looks like a bound violation through a type alias, but every expanded argument is within its bound.
interface Entity {
    val id: Long
}

class Repository<E : Entity, C : Collection<E>>(val items: C) {
    fun ids(): List<Long> = items.map { it.id }
}

typealias ListRepository<T> = Repository<T, List<T>>
typealias Repo<T> = ListRepository<T>

class Order(override val id: Long) : Entity

class Shelf<K : Any> {
    inner class Slot<V>(val key: K, val value: V)
}

val orders: Repo<Order> = Repo(listOf(Order(1)))
val more = ListRepository<Order>(emptyList())

fun slot(shelf: Shelf<String>): Shelf<String>.Slot<Int> = shelf.Slot("a", 1)

fun <T : Entity> wrap(items: List<T>): Repo<T> = Repo(items)
