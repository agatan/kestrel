// Valid: overrides of generic members with substituted type arguments.
package converters

interface Converter<in A, out B> {
    fun convert(value: A): B
    fun <C> then(next: Converter<B, C>): Converter<A, C>
}

class Length : Converter<String, Int> {
    override fun convert(value: String): Int = value.length

    override fun <C> then(next: Converter<Int, C>): Converter<String, C> = object : Converter<String, C> {
        override fun convert(value: String): C = next.convert(this@Length.convert(value))
        override fun <D> then(next: Converter<C, D>): Converter<String, D> = TODO()
    }
}

abstract class Base<T> {
    abstract fun merge(a: T, b: T): T
}

class Sum : Base<Int>() {
    override fun merge(a: Int, b: Int): Int = a + b
}
