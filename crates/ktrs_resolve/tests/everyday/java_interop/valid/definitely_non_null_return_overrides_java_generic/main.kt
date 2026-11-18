// Valid: Box<E & Any> overrides the Java return type Box<E> (a flexible type argument).
open class PresentSource<E>(private val element: E) : Source<E> {
    override fun load(): Box<E & Any> = Box(element!!)
}

open class Cached<S>(private val cached: S) {
    fun load(): Box<S & Any> = Box(cached!!)
}

class CachedSource<D>(element: D) : Source<D>, Cached<D>(element)

fun first(source: PresentSource<String?>): String = source.load().get()
