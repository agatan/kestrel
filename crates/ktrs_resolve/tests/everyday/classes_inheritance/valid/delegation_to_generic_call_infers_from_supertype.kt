// Delegating an interface to a generic constructor or factory call without type arguments: the
// delegated super type is the expected type that infers them.
interface Repository<T> {
    fun load(id: Long): T?
}

class InMemoryRepository<T> : Repository<T> {
    private val items = mutableMapOf<Long, T>()
    override fun load(id: Long): T? = items[id]
}

fun <T> emptyRepository(): Repository<T> = InMemoryRepository()

class User(val name: String)

class UserRepository : Repository<User> by InMemoryRepository()

class CachedUsers : Repository<User> by emptyRepository()

fun names(a: UserRepository, b: CachedUsers): List<String?> = listOf(a.load(1)?.name, b.load(2)?.name)
