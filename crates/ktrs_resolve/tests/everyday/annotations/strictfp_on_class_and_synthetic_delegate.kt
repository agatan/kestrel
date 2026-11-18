// @Strictfp moved from a function to its class, and @JvmSynthetic put on a delegate field.
package everyday.annotations

@Strictfp
class Geometry {
    fun area(r: Double): Double = 3.14159 * r * r
}

class Settings {
    @delegate:JvmSynthetic
    val name: String by lazy { "default" }
}
