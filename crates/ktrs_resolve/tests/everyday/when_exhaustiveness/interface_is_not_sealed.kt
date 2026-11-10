// The interface is not sealed, so the compiler cannot know that all implementations are covered.
package shapes.open

interface Shape
class Circle(val radius: Double) : Shape
class Square(val side: Double) : Shape

fun area(shape: Shape): Double = when (shape) {
    is Circle -> 3.14159 * shape.radius * shape.radius
    is Square -> shape.side * shape.side
}
