// Valid look-alike: the expression annotation has no use-site target; use-site targets stay on declarations.
@Retention(AnnotationRetention.SOURCE)
@Target(AnnotationTarget.EXPRESSION, AnnotationTarget.PROPERTY_GETTER)
annotation class Checked

class Counter {
    @get:Checked
    val limit: Int = 10
}

fun total(values: List<Int>): Int {
    var sum = 0
    @Checked
    for (value in values) {
        sum += value
    }
    val result = @Checked sum
    return result
}
