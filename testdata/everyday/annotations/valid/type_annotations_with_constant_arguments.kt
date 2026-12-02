// Type-use annotations with constant arguments in headers and bodies: nothing to report.
package everyday.annotations

@Target(AnnotationTarget.TYPE, AnnotationTarget.TYPE_PARAMETER, AnnotationTarget.VALUE_PARAMETER, AnnotationTarget.LOCAL_VARIABLE)
annotation class Limit(val value: Int)

const val SHORT = 16
const val LONG = SHORT * 4

interface Named

open class Label(val text: @Limit(SHORT) String) : @Limit(1) Named

class Heading<@Limit(LONG) T : @Limit(SHORT + 1) Any>(text: String, val payload: T) : Label(text)

val @receiver:Limit(SHORT) String.isShort: Boolean get() = length <= SHORT

fun <@Limit(2) T> @Limit(LONG) String.split(by: @Limit(1) Char, convert: (@Limit(SHORT) String) -> T): List<@Limit(SHORT) T> =
    split(by).map(convert)

fun render(labels: List<@Limit(LONG) Label>): String {
    val widest: @Limit(LONG) Int = labels.maxOfOrNull { it.text.length } ?: 0
    @Limit(SHORT) val padding = 2
    fun pad(text: @Limit(LONG) String): @Limit(LONG + SHORT) String = text.padEnd(widest + padding)
    val anonymous = object : @Limit(SHORT) Named {}
    val first = labels.firstOrNull() as @Limit(SHORT) Label?
    return labels.joinToString("") { pad(it.text) } + anonymous.hashCode() + first?.text
}
