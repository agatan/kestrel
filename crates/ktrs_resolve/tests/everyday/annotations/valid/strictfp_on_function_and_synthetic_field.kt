// @Strictfp on functions and @JvmSynthetic on fields and accessors are fine.
package everyday.annotations

class Geometry {
    @Strictfp
    fun area(r: Double): Double = 3.14159 * r * r
}

class Settings {
    @field:JvmSynthetic
    val id: Int = 1

    @get:JvmSynthetic
    val name: String by lazy { "default" }

    @JvmSynthetic
    fun reset() {}
}
