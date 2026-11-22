// A local class overrides members that its local open base class itself overrides: those stay open.
package everyday.modifiers

interface Formatter {
    fun format(value: Int): String
    val name: String
}

fun formatters(): List<Formatter> {
    open class Plain : Formatter {
        override fun format(value: Int): String = value.toString()
        override val name: String get() = "plain"
    }

    class Padded : Plain() {
        override fun format(value: Int): String = super.format(value).padStart(4, '0')
        override val name: String get() = "padded"
    }

    val quoted = object : Plain() {
        override fun format(value: Int): String = "'" + super.format(value) + "'"
    }
    return listOf(Plain(), Padded(), quoted)
}
