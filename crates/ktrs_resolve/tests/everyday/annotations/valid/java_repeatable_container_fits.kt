// Repeatable annotations with a fitting explicit container, and a Kotlin repeatable annotation applied twice.
package everyday.annotations

@java.lang.annotation.Repeatable(Tags::class)
@Target(AnnotationTarget.CLASS, AnnotationTarget.FUNCTION)
annotation class Tag(val name: String)

@Target(AnnotationTarget.CLASS, AnnotationTarget.FUNCTION)
annotation class Tags(val value: Array<Tag>, val note: String = "")

@Repeatable
annotation class Label(val text: String) {
    class Holder
}

@Tag("a")
@Tag("b")
@Label("x")
@Label("y")
class Tagged

@Tags([Tag("a"), Tag("b")])
@Tag("c")
fun tagged() {}
