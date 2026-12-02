// The primary constructor got a new parameter; the secondary one still delegates the old way.
package geo

class Location(val latitude: Double, val longitude: Double, val label: String) {
    constructor(pair: Pair<Double, Double>) : this(pair.first, pair.second)
}
