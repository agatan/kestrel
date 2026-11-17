// Valid: classifiers deprecated with level HIDDEN do not shadow a visible class or a companion property of the same name.
package app

open class Base {
    @Deprecated("Use the top-level Entry", level = DeprecationLevel.HIDDEN)
    class Entry
}

class Entry {
    fun open() {}
}

class Derived : Base() {
    fun use(entry: Entry) {
        entry.open()
    }
}

class Limits {
    companion object {
        const val MAX: Int = 42
    }

    @Deprecated("Use the constant", level = DeprecationLevel.HIDDEN)
    object MAX
}

fun max(): Long = Limits.MAX.toLong()
