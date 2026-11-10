// A `var` property cannot be smart cast: it may change between the check and the use.
package shapes

open class Shape
class Circle(val radius: Double) : Shape()

class Canvas {
    var selected: Shape = Shape()

    fun selectedRadius(): Double {
        if (selected is Circle) {
            return selected.radius
        }
        return 0.0
    }
}
