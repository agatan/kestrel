// A constructor property cannot be abstract; it has a value from the constructor.
package shapes

abstract class Shape(abstract val name: String) {
    abstract fun area(): Double
}

class Square(private val side: Double) : Shape("square") {
    override fun area(): Double = side * side
}
