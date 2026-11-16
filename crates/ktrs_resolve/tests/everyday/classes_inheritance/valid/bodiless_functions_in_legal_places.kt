// Valid: functions without a body where Kotlin allows them (interfaces, abstract, sealed and enum classes, external).
package shapes

interface Shape {
    fun area(): Double
    fun name(): String = "shape"
    private fun describe(): String = "${name()} of ${area()}"
    fun summary(): String = describe()
}

abstract class Polygon : Shape {
    abstract fun corners(): Int
    protected abstract fun scale(factor: Double): Polygon
}

sealed class Curve : Shape {
    abstract fun length(): Double
}

enum class Unit {
    METER {
        override fun factor() = 1.0
    },
    FOOT {
        override fun factor() = 0.3048
    };

    abstract fun factor(): Double
}

class Native {
    external fun checksum(data: ByteArray): Long
}

external fun nativeVersion(): Int

object Registry {
    fun register(shape: Shape): String {
        fun label(s: Shape): String = s.name()
        val listener = object : Shape {
            override fun area() = 0.0
        }
        return label(shape) + label(listener)
    }
}
