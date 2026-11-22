// Valid look-alike: a callable reference to the property itself inside its accessor, and to a member from a function.
class Counter(start: Int) {
    var count: Int = start
        get() {
            val reader = this::step
            return field + reader.get()
        }

    val step: Int = 1

    fun describe(prefix: String): String {
        val reader = this::count
        return prefix + reader.get()
    }
}
