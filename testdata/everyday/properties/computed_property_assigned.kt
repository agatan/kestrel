// A property with only a getter cannot be assigned.
package geometry

class Rectangle(var width: Int, var height: Int) {
    val area: Int
        get() = width * height
}

fun reset(rectangle: Rectangle) {
    rectangle.area = 0
}
