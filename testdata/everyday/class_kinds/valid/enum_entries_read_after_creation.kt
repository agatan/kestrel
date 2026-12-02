// Valid: entries are read by an earlier entry's successor, in functions, lambdas and lazy properties.
enum class Level(val weight: Int) {
    LOW(1),
    HIGH(LOW.weight + 1),
    TOP(HIGH.weight * 2) {
        override fun next(): Level = LOW
    };

    val heavier: List<Level> by lazy { entries.filter { it.weight > weight } }
    val comparator = { other: Level -> other == TOP }

    open fun next(): Level = if (this == LOW) HIGH else TOP

    companion object {
        val default = LOW
    }
}
