// Valid: defaults, copy, componentN, body properties, interfaces, nested data classes.
package geo

interface Labeled {
    val label: String
}

data class Coordinates(val latitude: Double, val longitude: Double, override val label: String = "") : Labeled {
    val isNorthern: Boolean get() = latitude > 0
    var visits = 0

    data class Box(val topLeft: Coordinates, val bottomRight: Coordinates)
}

fun demo(): String {
    val berlin = Coordinates(52.5, 13.4, "Berlin")
    val (lat, lon) = berlin
    val moved = berlin.copy(longitude = lon + 1)
    val box = Coordinates.Box(berlin, moved)
    return "${berlin.component3()} $lat ${box.topLeft == berlin} ${moved.hashCode()} $berlin"
}
