import kotlin.reflect.KClass
enum class Color { RED, BLUE }
annotation class Nested(val flag: Boolean = true)
annotation class Options(val name: String, val kind: KClass<*>, val values: Array<String>, val colors: Array<Color>, val nested: Nested, val numbers: IntArray)
@Repeatable annotation class Tag(val label: String)
@Tag("one") @Tag("two") class Repeated
@Options("test", String::class, ["a"], [Color.RED], Nested(), [1, 2]) data class Row(val value: Int)
@Target(AnnotationTarget.EXPRESSION) @Retention(AnnotationRetention.SOURCE) annotation class Expr
