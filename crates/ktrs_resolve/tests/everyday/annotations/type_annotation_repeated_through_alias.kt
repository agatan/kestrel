// Mistake: a type annotation is written again on a use of an alias that already carries it.
@Target(AnnotationTarget.TYPE)
annotation class Sanitized

typealias SafeText = @Sanitized String

typealias Marked = Sanitized

fun render(text: @Sanitized SafeText): String = text

fun names(): List<@Sanitized SafeText> = listOf("a")

fun length(text: String): Int {
    return (@Suppress("unused") @Suppress("x") text).length
}
