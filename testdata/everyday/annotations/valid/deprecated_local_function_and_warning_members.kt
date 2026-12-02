// Looks like the use of deprecated local declarations, but a local function is never reported and the members are only warnings.
fun report(values: List<Int>): String {
    @Deprecated("Use wide()", level = DeprecationLevel.ERROR)
    fun narrow(value: Int): String = value.toString()

    class Formatter {
        @Deprecated("Use wide()")
        fun old(value: Int): String = value.toString()

        fun wide(value: Int): String = value.toString().padStart(8)
    }

    val formatter = Formatter()
    return narrow(values.size) + formatter.old(1) + formatter.wide(2)
}
