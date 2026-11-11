// Valid: supertype lists as application code writes them (exceptions with secondary constructors, sealed hierarchies, delegation, generic bases, Java superclasses, function types).
package shop

import java.io.Closeable
import java.util.concurrent.Callable

open class DomainException : RuntimeException {
    constructor(message: String) : super(message)
    constructor(message: String, cause: Throwable) : super(message, cause)
    constructor(cause: Throwable) : super(cause)
}

class NotFound(val id: Long) : DomainException("not found: $id")

class Timeout : DomainException {
    val millis: Long

    constructor(millis: Long) : super("timeout after $millis ms") {
        this.millis = millis
    }

    constructor() : this(1000)
}

sealed class Result<out T> {
    data class Ok<T>(val value: T) : Result<T>()
    data class Failed(val error: Throwable) : Result<Nothing>()
    object Pending : Result<Nothing>()
}

sealed interface Event {
    val at: Long
}

data class Created(override val at: Long, val name: String) : Event
data object Stopped : Event {
    override val at: Long = 0
}

interface Repository<T, ID> {
    fun find(id: ID): T?
    fun all(): List<T> = emptyList()
}

abstract class CachingRepository<T : Any, ID : Any>(private val delegate: Repository<T, ID>) : Repository<T, ID> by delegate, Closeable {
    private val cache = HashMap<ID, T>()

    override fun find(id: ID): T? = cache[id] ?: delegate.find(id)?.also { cache[id] = it }

    override fun close() = cache.clear()
}

class Users(source: Repository<String, Int>) : CachingRepository<String, Int>(source), Comparable<Users> {
    override fun compareTo(other: Users): Int = 0
}

typealias Handler = (String) -> Unit
typealias Base = DomainException

class Printer : Handler, Callable<Int> {
    override fun invoke(text: String) = println(text)
    override fun call(): Int = 2
}

class Counter : () -> Int {
    override fun invoke(): Int = 1
}

class Wrapped(cause: Throwable) : Base(cause)

enum class Level(val weight: Int) : Comparable<Level>, java.io.Serializable {
    LOW(1), HIGH(2) {
        override fun toString() = "!"
    }
}

class Registry : LinkedHashMap<String, Handler>(), Closeable {
    override fun close() {}
}

class Outer<T>(val value: T) {
    open inner class Node(val next: Node?)
    inner class Leaf : Node(null)
    open class Static
    class StaticChild : Static()
}

fun listeners(): List<Any> {
    open class Local(val n: Int)
    class LocalChild : Local(1), Runnable {
        override fun run() {}
    }
    val anonymous = object : Local(2), Closeable {
        override fun close() {}
    }
    val thread = object : Thread() {
        override fun run() {}
    }
    return listOf(LocalChild(), anonymous, thread, object : DomainException("x") {})
}
