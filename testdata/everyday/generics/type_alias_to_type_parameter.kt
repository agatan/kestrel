// Mistake: a type alias that expands to a type parameter, a nested one that captures the type parameter of its class, a local one.
typealias Same<T> = T

class Repository<T> {
    inner class Page

    typealias Pages = Page
}

fun load() {
    typealias Key = String
}
