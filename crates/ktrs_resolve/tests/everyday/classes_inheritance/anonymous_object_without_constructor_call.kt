// The abstract class in an object expression needs its constructor call.
package comparing

abstract class Rule(val name: String = "rule") {
    abstract fun check(value: Int): Boolean
}

val positive = object : Rule {
    override fun check(value: Int): Boolean = value > 0
}
