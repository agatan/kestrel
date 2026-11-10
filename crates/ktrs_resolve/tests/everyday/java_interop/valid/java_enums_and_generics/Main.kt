// Valid: a Java enum in an exhaustive `when`, Java generics, a Java interface with a default method.
package app

import legacy.Box
import legacy.Named
import legacy.Status

class Tag(private val value: String) : Named {
    override fun name(): String = value
}

fun label(status: Status): String = when (status) {
    Status.OPEN -> "open"
    Status.CLOSED -> "closed"
}

fun demo(): String {
    val box = Box("text")
    val length: Int = box.get().length
    val numbers: Box<Int> = Box.of(1)
    val other = box.map { it.length }.get() + numbers.get()
    return Tag("t").display() + length + other + Status.valueOf("OPEN").ordinal + Status.values().size
}
