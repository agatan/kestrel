// `self` is not a Kotlin keyword.
package points

class Point(val x: Int, val y: Int) {
    fun moved(dx: Int): Point = Point(self.x + dx, self.y)
}
