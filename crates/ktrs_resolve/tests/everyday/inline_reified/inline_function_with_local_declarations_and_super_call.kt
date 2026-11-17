// A public inline function declares a local function and class, and a public inline member calls super.
package everyday.inline

open class Base {
    open fun describe(): String = "base"
}

interface Formatter {
    fun format(value: Int, width: Int = 4): String
}

class Derived : Base(), Formatter {
    inline fun describeTwice(): String = super.describe() + describe()

    override inline fun format(value: Int, width: Int): String = value.toString().padStart(width)
}

inline fun compute(block: () -> Int): Int {
    fun twice(x: Int): Int = x * 2
    class Holder(val value: Int)
    return twice(Holder(block()).value)
}
