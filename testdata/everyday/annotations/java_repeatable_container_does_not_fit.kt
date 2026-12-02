// A Kotlin annotation names its container with java.lang.annotation.Repeatable, but the container does not fit.
package everyday.annotations

@java.lang.annotation.Repeatable(Tags::class)
annotation class Tag(val name: String)

annotation class Tags(val value: Array<String>)

@java.lang.annotation.Repeatable(Roles::class)
annotation class Role(val name: String)

@Retention(AnnotationRetention.SOURCE)
annotation class Roles(val value: Array<Role>, val owner: String)

@Repeatable
annotation class Label(val text: String) {
    class Container
}
