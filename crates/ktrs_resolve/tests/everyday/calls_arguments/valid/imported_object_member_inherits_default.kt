// A function of an object imported by name and called without an argument whose default value
// is declared only by the overridden function of the base class.
import Defaults.format

open class Formatter {
    open fun format(value: Int, prefix: String = "#"): String = prefix + value
}

object Defaults : Formatter() {
    override fun format(value: Int, prefix: String): String = "$prefix$value!"
}

fun main() {
    println(format(42))
    println(Defaults.format(7))
}
