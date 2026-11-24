// Valid: type annotations inside a body with arguments of the right types.
@Target(AnnotationTarget.TYPE)
annotation class Unit(val symbol: String)

fun distances(raw: List<Any>): List<Double> {
    val meters: @Unit("m") Double = 0.0
    val parsed = raw.map { it as @Unit("m") Double }
    return listOf<@Unit("m") Double>(meters) + parsed
}
