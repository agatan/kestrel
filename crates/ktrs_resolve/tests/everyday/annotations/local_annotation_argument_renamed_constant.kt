// A constant was renamed; annotations inside a function body still use the old name.
package everyday.annotations

@Target(AnnotationTarget.TYPE, AnnotationTarget.LOCAL_VARIABLE)
annotation class Unit(val name: String)

const val METRES = "m"

fun distance(steps: Int): Double {
    @Unit(METERS) val stride = 0.75
    val total: @Unit(METERS) Double = steps * stride
    return total
}
