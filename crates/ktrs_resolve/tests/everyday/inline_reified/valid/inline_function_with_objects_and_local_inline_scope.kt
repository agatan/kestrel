// Inline functions whose bodies use object literals with members, and super calls from private or non-inline code.
package everyday.inline

open class Base {
    open fun describe(): String = "base"

    protected fun secret(): Int = 1
}

class Derived : Base() {
    fun describeTwice(): String = super.describe() + describe()

    private inline fun privately(): String = super.describe()

    fun use(): String = privately()
}

interface Task {
    fun run(): Int
}

inline fun task(crossinline block: () -> Int): Task = object : Task {
    fun helper(x: Int): Int = x + 1

    override fun run(): Int = helper(block())
}

inline fun derived(crossinline block: () -> Int): Base = object : Base() {
    override fun describe(): String = super.describe() + secret() + block()
}

fun plain(): Int {
    fun local(x: Int): Int = x * 2
    class Holder(val value: Int)
    return local(Holder(1).value)
}
