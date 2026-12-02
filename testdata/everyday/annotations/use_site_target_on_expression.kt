// Mistake: an annotation on an expression is written with a use-site target.
@Retention(AnnotationRetention.SOURCE)
@Target(AnnotationTarget.EXPRESSION)
annotation class Checked

fun total(values: List<Int>): Int {
    var sum = 0
    @get:Checked
    for (value in values) {
        sum += value
    }
    val result = @field:Checked sum
    return result
}
