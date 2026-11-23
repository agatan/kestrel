// Valid: inside a builder lambda, an overload taking an Iterable wins over the vararg overload of the same name.
package shop.tags

class TagSet<T>

class TagSetBuilder<T> {
    private val items = mutableListOf<T>()

    fun tags(vararg values: T): TagSetBuilder<T> {
        items.addAll(values)
        return this
    }

    fun tags(values: Iterable<T>): TagSetBuilder<T> {
        items.addAll(values)
        return this
    }

    fun build(): TagSet<T> = TagSet()
}

fun <T : Any> tagSetOf(init: TagSetBuilder<T>.() -> Unit): TagSet<T> = TagSetBuilder<T>().apply(init).build()

val seasonal: TagSet<String> = tagSetOf {
    tags(listOf("summer", "winter"))
}

fun main() {
    println(seasonal)
}
