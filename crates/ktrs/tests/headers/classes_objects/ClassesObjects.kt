package headers.classesobjects

abstract class Shape(val name: String) {
    abstract val area: Double
    abstract fun scale(factor: Double): Shape
    open fun describe(): String = name
    protected open val sides: Int get() = 0
    internal var counter: Int = 0
}
open class Rectangle(val width: Double, val height: Double) : Shape("rect") {
    constructor(side: Double) : this(side, side)
    private constructor(text: String, unused: Int) : this(text.length.toDouble())
    override val area: Double get() = width * height
    override fun scale(factor: Double): Rectangle = Rectangle(width * factor, height * factor)
    final override fun describe(): String = "rect"
    override val sides: Int = 4
    init { counter++ }
}
object Registry : Comparable<Registry> {
    val names: MutableList<String> = mutableListOf()
    var size: Int = 0
    private val hidden = 1
    fun register(name: String): Boolean = names.add(name)
    override fun compareTo(other: Registry): Int = 0
}
class Holder private constructor(val value: Long) {
    companion object Factory {
        val DEFAULT: Holder = Holder(0)
        var created: Int = 0
        private var secret = "s"
        fun of(value: Long): Holder = Holder(value)
    }
}
interface WithCompanion {
    companion object {
        val instanceName: String = "x"
        fun make(): WithCompanion = object : WithCompanion {}
    }
}
