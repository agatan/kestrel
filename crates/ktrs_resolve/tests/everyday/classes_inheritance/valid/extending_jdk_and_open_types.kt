// Valid: non-final JDK classes, open nested classes, abstract and sealed classes as supertypes.
package extensions

import java.util.concurrent.atomic.AtomicInteger

class Registry : HashMap<String, Int>() {
    override fun get(key: String): Int = super.get(key) ?: 0
}

class Countdown(private val from: AtomicInteger) : Thread("countdown"), Comparable<Countdown> {
    override fun run() {
        while (from.decrementAndGet() > 0) yield()
    }

    override fun compareTo(other: Countdown): Int = from.get() - other.from.get()
}

class ParseException(line: Int, cause: Throwable? = null) : RuntimeException("line $line", cause)

open class Outer {
    open class Nested
    abstract inner class Inner
    sealed class State
}

class Special : Outer.Nested()

class Holder : Outer() {
    inner class Leaf : Inner()
    object Idle : State()
}

val writer = object : java.io.StringWriter() {
    override fun toString(): String = "[" + super.toString() + "]"
}
