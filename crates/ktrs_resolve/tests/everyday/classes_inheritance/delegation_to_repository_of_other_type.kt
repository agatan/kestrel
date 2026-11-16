// The delegate of `Repository<User>` is a repository of another element type.
interface Repository<T> {
    fun load(id: Long): T?
}

class InMemoryRepository<T> : Repository<T> {
    private val items = mutableMapOf<Long, T>()
    override fun load(id: Long): T? = items[id]
}

class User(val name: String)
class Order(val total: Int)

class UserRepository : Repository<User> by InMemoryRepository<Order>()

fun name(r: UserRepository): String? = r.load(1)?.name
