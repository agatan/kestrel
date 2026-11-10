// Valid: the subclasses of a sealed interface live in two files; every one is handled.
package shapes

sealed interface Shape

class Circle(val radius: Double) : Shape

fun area(shape: Shape): Double = when (shape) {
    is Circle -> 3.14159 * shape.radius * shape.radius
    is Square -> shape.side * shape.side
}
