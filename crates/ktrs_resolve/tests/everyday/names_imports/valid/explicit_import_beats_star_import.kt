// Valid: `List` exists in java.awt and java.util; explicit imports and Kotlin's own List win.
package ui

import java.awt.*
import java.util.*
import java.util.ArrayList

fun points(): List<Point> {
    val result = ArrayList<Point>()
    result.add(Point(0, 0))
    return result
}
