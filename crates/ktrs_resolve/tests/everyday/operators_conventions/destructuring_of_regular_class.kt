// The class is not a data class and declares no componentN functions.
package geometry

class Size(val width: Int, val height: Int)

fun area(size: Size): Int {
    val (width, height) = size
    return width * height
}
