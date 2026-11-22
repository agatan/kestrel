// Valid look-alike: aliases with their own type parameters, to function types and nested in a class without using its type parameter.
typealias Wrapped<T> = List<T>

typealias Handler<T> = (T) -> Unit

class Repository<T> {
    class Page

    typealias Pages = List<Page>

    typealias Index<K> = Map<K, Page>

    fun pages(): Pages = emptyList()
}

fun load(handler: Handler<String>, items: Wrapped<String>) {
    items.forEach(handler)
}
