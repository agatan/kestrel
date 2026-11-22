// Valid look-alike: the annotation is on the type parameter itself, the where clause has none, the alias is plain.
@Target(AnnotationTarget.TYPE_PARAMETER)
annotation class Tagged(val name: String)

class Registry<@Tagged("entry") T : Annotation> {
    fun register(entry: T): String = entry.toString()
}

fun <@Tagged("item") T> sorted(items: List<T>): List<T> where T : Comparable<T> = items.sorted()

typealias Quiet = Suppress

@Quiet("unused")
fun helper() {}
