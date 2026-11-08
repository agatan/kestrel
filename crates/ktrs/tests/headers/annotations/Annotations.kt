package headers.annotations

import kotlin.reflect.KClass

@Retention(AnnotationRetention.RUNTIME)
@Target(AnnotationTarget.CLASS, AnnotationTarget.FUNCTION, AnnotationTarget.VALUE_PARAMETER, AnnotationTarget.FIELD, AnnotationTarget.PROPERTY_GETTER)
annotation class RuntimeMark(val text: String = "default", val numbers: IntArray = [1, 2], val type: KClass<*> = String::class)
@Retention(AnnotationRetention.BINARY)
@Target(AnnotationTarget.CLASS, AnnotationTarget.FUNCTION, AnnotationTarget.VALUE_PARAMETER)
annotation class BinaryMark(val flag: Boolean, val direction: Choice = Choice.A)
enum class Choice { A, B }
@RuntimeMark("class", [3, 4], Int::class)
@BinaryMark(true, Choice.B)
class Annotated {
    @field:RuntimeMark("field") @get:RuntimeMark("getter") val value: String = "x"
    @RuntimeMark("method") @BinaryMark(false)
    fun call(@RuntimeMark("parameter") @BinaryMark(true) value: String): String = value
}
