// Valid until 2.5: an `operator fun equals` that does not override Any.equals is only a warning
// in an enum entry and in an anonymous object (kotlinc 2.4.21), and nothing at all without `operator`.
enum class Unit2 {
    Meter {
        operator fun equals(other: Unit2): Boolean = other === Meter
    },
    Foot {
        fun equals(other: Unit2, tolerance: Int): Boolean = tolerance >= 0 && other === Foot
    },
}

val comparer = object {
    operator fun equals(other: Int): Boolean = other == 0
    override fun equals(other: Any?): Boolean = other === this
    override fun hashCode(): Int = 0
}
