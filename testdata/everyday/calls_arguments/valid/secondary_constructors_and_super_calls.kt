// Valid: secondary constructors delegating with all arguments, also via named arguments.
package geo

open class Location(val latitude: Double, val longitude: Double, val label: String = "") {
    constructor(pair: Pair<Double, Double>) : this(pair.first, pair.second)
    constructor(text: String) : this(label = text, latitude = 0.0, longitude = 0.0)
}

class City(name: String) : Location(name)

val origin = Location(0.0 to 0.0)
val berlin = City("Berlin")
