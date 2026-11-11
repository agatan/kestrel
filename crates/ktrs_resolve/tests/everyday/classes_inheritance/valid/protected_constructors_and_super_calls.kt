// Valid: protected constructors used in super calls and inside the class, super calls with all arguments, abstract classes created through subclasses and anonymous objects.
package shapes

abstract class Shape protected constructor(val name: String) {
    abstract fun area(): Double
    open fun describe(precision: Int = 2): String = "$name %.${precision}f".format(area())

    companion object {
        fun unit(): Shape = object : Shape("unit") {
            override fun area(): Double = 1.0
        }
    }
}

open class Rectangle protected constructor(val width: Double, val height: Double, name: String) : Shape(name) {
    constructor(width: Double, height: Double) : this(width, height, "rectangle")

    override fun area(): Double = width * height
    override fun describe(precision: Int): String = super.describe(precision) + " ($width x $height)"

    fun rotated(): Rectangle = Rectangle(height, width, name)
}

class Square(side: Double) : Rectangle(side, side, "square") {
    override fun describe(precision: Int): String = "square: " + super.describe(precision)
}

sealed class Outcome {
    class Done(val shape: Shape) : Outcome()
    object Skipped : Outcome()
}

fun build(side: Double?): Outcome = if (side == null) Outcome.Skipped else Outcome.Done(Square(side).rotated())

fun describe(outcome: Outcome): String = when (outcome) {
    is Outcome.Done -> outcome.shape.describe()
    Outcome.Skipped -> Shape.unit().describe(0)
}
