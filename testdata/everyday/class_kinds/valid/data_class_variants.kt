// Valid: data classes with one property, private properties, collections instead of varargs, private constructors.
package dto

data class Wrapper(val value: String)

data class Credentials(val user: String, private val secret: String) {
    fun matches(candidate: String): Boolean = candidate == secret
}

data class Tagged(val title: String, val tags: List<String> = emptyList()) {
    constructor(title: String, vararg tags: String) : this(title, tags.toList())
}

data class Money private constructor(val cents: Long) {
    companion object {
        fun of(euros: Int): Money = Money(euros * 100L)
    }
}

data class Node<T>(val value: T, var next: Node<T>? = null)

data object Empty

abstract class Base(open val id: Long)

data class Entity(override val id: Long, val name: String) : Base(id)

val tagged = Tagged("a", "x", "y").copy(title = "b")
fun user(): String {
    val (user) = Credentials("ada", "pw")
    return user
}
val same = Wrapper("a") == Wrapper("a") && Empty.toString() == "Empty" && Node(1, Node(2)).next?.value == 2
