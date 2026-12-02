// Valid: a class token passed explicitly, casts of type parameters (unchecked), lists instead of arrays.
package json

class Json {
    fun <T : Any> decode(text: String, type: Class<T>): T = type.cast(text)

    inline fun <reified T : Any> decode(text: String): T = decode(text, T::class.java)
}

fun <T> buffer(size: Int, fill: T): List<T> = List(size) { fill }

fun <T> describe(value: T): String = value.toString() + (value is String)

val text: String = Json().decode("x")
