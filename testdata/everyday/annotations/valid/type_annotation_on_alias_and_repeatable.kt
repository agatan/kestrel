// Valid look-alike: the alias carries one annotation and the use site another, or a repeatable one twice.
@Target(AnnotationTarget.TYPE)
annotation class Sanitized

@Target(AnnotationTarget.TYPE)
annotation class Trimmed

@Target(AnnotationTarget.TYPE)
@Repeatable
annotation class Tag(val name: String)

typealias SafeText = @Sanitized String

typealias Tagged = @Tag("a") String

fun render(text: @Trimmed SafeText): String = text

fun names(): List<@Trimmed SafeText> = listOf("a")

fun tagged(text: @Tag("b") Tagged): @Tag("c") @Tag("d") String = text
