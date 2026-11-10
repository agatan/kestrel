// `T::class` needs a reified type parameter of an inline function.
package json

class Json {
    fun <T> decode(text: String): T {
        println("decoding ${T::class.simpleName}")
        throw UnsupportedOperationException(text)
    }
}
