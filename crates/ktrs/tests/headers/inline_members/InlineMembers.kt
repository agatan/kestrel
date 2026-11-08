package headers.inlinemembers

interface Shape { fun area(): Double }

@JvmInline
value class Meters(val value: Double) : Comparable<Meters>, Shape {
    operator fun plus(other: Meters): Meters = Meters(value + other.value)
    fun times(k: Int): Double = value * k
    fun label(prefix: String = "m"): String = prefix
    val half: Meters get() = Meters(value / 2)
    val doubled: Double get() = value * 2
    override fun compareTo(other: Meters): Int = value.compareTo(other.value)
    override fun area(): Double = value
    override fun toString(): String = "m"
    companion object {
        val ZERO: Meters = Meters(0.0)
        fun of(d: Double): Meters = Meters(d)
    }
}

@JvmInline
value class Email private constructor(val address: String) {
    fun domain(): String = address
    companion object {
        fun parse(text: String): Email? = null
    }
}
