package headers.hierarchyshapes

abstract class Identifier<T> {
    abstract val value: T
    final override fun toString(): String = value.toString()
    final override fun hashCode(): Int = value.hashCode()
    final override fun equals(other: Any?): Boolean = other is Identifier<*> && value == other.value
}
data class NumericId(override val value: Long) : Identifier<Long>()
sealed class Account(override val value: String) : Identifier<String>() {
    private data class Unknown(override val value: String) : Account(value)
    data class Known(override val value: String) : Account(value)
}

sealed interface Locator {
    val path: String
    private interface Parser { fun parse(text: String): Locator? = null }
    private sealed interface Segment : Locator {
        interface Fixed : Segment {
            override val path: String get() = "/"
            companion object { fun root(): String = "/" }
        }
    }
    data class Remote(val host: String) : Locator {
        override val path: String = host
        companion object : Parser
    }
    private companion object { const val SEPARATOR = "/" }
}

class Pair2 { companion object { val label: String = "c" } val label: String = "i" }

abstract class Bag<T> : Iterable<T>
abstract class MutableBag<T> : MutableList<T>, Comparable<MutableBag<T>>

class Worker {
    @Synchronized fun run() {}
    @Volatile var state: Int = 0
    @Transient val cache: String = ""
    fun log(vararg entries: kotlin.Pair<String, Any>) {}
}
