// A type alias hides the bound of the class it expands to: the argument must still satisfy it.
interface Entity {
    val id: Long
}

class Repository<E : Entity> {
    private val items = mutableListOf<E>()

    fun add(item: E) {
        items.add(item)
    }

    fun ids(): List<Long> = items.map { it.id }
}

typealias Repo<T> = Repository<T>

class Order(override val id: Long) : Entity

val orders: Repo<Order> = Repo()

fun create(): Repo<String> = Repo<String>()
