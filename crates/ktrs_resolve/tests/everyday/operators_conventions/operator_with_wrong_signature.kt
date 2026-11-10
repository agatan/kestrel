// `compareTo` must return Int.
package weights

class Weight(val grams: Int) {
    operator fun compareTo(other: Weight): Boolean = grams > other.grams
}
