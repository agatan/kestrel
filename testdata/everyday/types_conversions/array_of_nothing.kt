// Mistake: arrays whose element type is Nothing, written as a type, inferred for an expression, or behind a type alias.
typealias Empty = Array<Nothing>

class Buffer {
    val slots: Array<Nothing>? = null
    val holes: Array<Nothing?>? = null

    fun fill(rows: List<Array<Nothing>>) {}
}

fun <T> allocate(): Array<T>? = null

fun build() {
    val nothing = allocate<Nothing>()
    val nulls = arrayOfNulls<Nothing>(3)
}
