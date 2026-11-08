package headers.interfaces

interface Repository<T, ID> {
    fun find(id: ID): T?
    fun all(): List<T>
    fun count(): Int = all().size
    fun exists(id: ID): Boolean = find(id) != null
    val name: String
    val description: String get() = "repo $name"
    var limit: Int
}
interface Named {
    val name: String
    fun greet(prefix: String = "Hello"): String = "$prefix $name"
}
interface Mixed : Repository<String, Int>, Named {
    override val name: String get() = "mixed"
    fun <R> transform(block: (String) -> R): List<R> = all().map(block)
}
fun interface Predicate<in T> { fun test(value: T): Boolean }
interface Constants {
    companion object {
        const val VERSION: Int = 3
        @JvmField val DEFAULT_NAME: String = "default"
    }
}
abstract class Base : Named {
    abstract override val name: String
}
