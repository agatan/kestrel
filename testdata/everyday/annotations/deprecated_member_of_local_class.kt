// Members of a local class and of an anonymous object deprecated with level ERROR are still used.
fun report(values: List<Int>): String {
    class Formatter {
        @Deprecated("Use wide()", level = DeprecationLevel.ERROR)
        fun narrow(value: Int): String = value.toString()

        fun wide(value: Int): String = value.toString().padStart(8)
    }

    val totals = object {
        @Deprecated("Use sum", level = DeprecationLevel.ERROR)
        val count: Int
            get() = values.size

        val sum: Int = values.sum()
    }

    val formatter = Formatter()
    return formatter.narrow(totals.count) + formatter.wide(totals.sum)
}
