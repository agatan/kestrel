// The arguments of type annotations inside a body (local variable types, casts, type
// arguments) are checked like those of declaration types.
@Target(AnnotationTarget.TYPE)
annotation class Unit(val symbol: String)

fun distances(raw: List<Any>): List<Double> {
    val meters: @Unit(1) Double = 0.0
    val parsed = raw.map { it as @Unit(2) Double }
    return listOf<@Unit(3) Double>(meters) + parsed
}
