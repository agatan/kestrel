// Valid: members of anonymous objects and local classes are operators and infix functions through what they override.
import kotlin.properties.ReadOnlyProperty
import kotlin.reflect.KProperty

interface Grid {
    operator fun get(row: Int, column: Int): Int

    infix fun shiftedBy(offset: Int): Grid
}

private fun setting(default: String) = object : ReadOnlyProperty<Any?, String> {
    override fun getValue(thisRef: Any?, property: KProperty<*>): String = default + property.name
}

object Settings {
    val theme by setting("light")
}

fun diagonal(size: Int): Int {
    val grid = object : Grid {
        override fun get(row: Int, column: Int): Int = if (row == column) 1 else 0

        override fun shiftedBy(offset: Int): Grid = this
    }

    class Version(val major: Int) : Comparable<Version> {
        override fun compareTo(other: Version): Int = major - other.major
    }

    val shifted = grid shiftedBy 1
    return if (Version(2) > Version(1)) shifted[size, size] else grid[0, 0]
}
