// Valid: smart casts on a local `val`, a parameter and a `val` property of the same module.
package shapes

sealed class Shape
class Circle(val radius: Double) : Shape()
class Square(val side: Double) : Shape()

class Canvas(val selected: Shape) {
    fun selectedRadius(): Double {
        if (selected is Circle) {
            return selected.radius
        }
        return 0.0
    }
}

fun area(shape: Shape): Double {
    if (shape !is Circle) return (shape as Square).side * shape.side
    return 3.14159 * shape.radius * shape.radius
}

fun describe(value: Any): String = when (value) {
    is String -> value.uppercase()
    is Int -> (value + 1).toString()
    is List<*> -> value.size.toString()
    else -> value.toString()
}
