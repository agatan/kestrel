// A positional argument follows a named one that is not in its own position.
package geometry

fun rectangle(x: Int, y: Int, width: Int, height: Int): String = "$x,$y ${width}x$height"

fun banner(): String = rectangle(width = 300, 0, 0, 50)
