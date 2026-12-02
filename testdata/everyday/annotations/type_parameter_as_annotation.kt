// Mistake: a type parameter used as an annotation, an annotation inside a where clause, an alias annotated with itself.
@Target(AnnotationTarget.TYPE_PARAMETER)
annotation class Tagged(val name: String)

class Registry<T : Annotation> {
    @T
    fun register() {}
}

fun <T> sorted(items: List<T>): List<T> where @Tagged("item") T : Comparable<T> = items.sorted()

typealias Quiet = @Quiet Suppress
