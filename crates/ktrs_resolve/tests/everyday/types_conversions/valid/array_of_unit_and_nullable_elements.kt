// Valid look-alike: arrays of Unit, of nullable elements and behind a type alias; Nothing only as a type argument of a list.
typealias Row = Array<String?>

class Buffer {
    val slots: Array<Unit>? = null
    val holes: Array<Any?>? = null
    val none: List<Nothing> = emptyList()

    fun fill(rows: List<Row>) {}
}

fun <T> allocate(): Array<T>? = null

fun build(): Int {
    val strings = allocate<String>()
    val nulls = arrayOfNulls<String>(3)
    return (strings?.size ?: 0) + nulls.size
}
