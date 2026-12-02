// Valid: the constructor of an inner class of a generic class, called where no type is expected.
package stacks

open class Stack<T> {
    inner class Cursor(val index: Int) {
        fun next() = Cursor(index + 1)
    }

    val first = Cursor(0)

    fun cursor() = Cursor(1)

    fun typed(): Cursor = Cursor(2)

    fun cursors(): List<Cursor> {
        val local = Cursor(3)
        return listOf(first, local)
    }
}

class IntStack : Stack<Int>() {
    fun top() = Cursor(4)
}

fun <T> Stack<T>.last() = Cursor(5)

fun outside(stack: Stack<String>) = stack.Cursor(6).next().index
