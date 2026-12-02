// Mistake: a callable reference to the backing field of a property, and to a parameter.
class Counter(start: Int) {
    var count: Int = start
        get() {
            val reader = ::field
            return field
        }

    fun describe(prefix: String): String {
        val reader = ::prefix
        return prefix + count
    }
}
