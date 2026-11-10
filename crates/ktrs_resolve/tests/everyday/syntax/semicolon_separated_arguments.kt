// Arguments separated by a semicolon instead of a comma.
package geometry.points

data class Point(val x: Int, val y: Int)

fun origin(): Point = Point(0; 0)
