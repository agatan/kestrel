// The class declares no `contains`.
package areas

class Area(val left: Int, val right: Int)

fun hit(area: Area, x: Int): Boolean = x in area
