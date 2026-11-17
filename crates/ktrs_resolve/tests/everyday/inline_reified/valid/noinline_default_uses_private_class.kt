// Valid: the default lambda of a `noinline` parameter is not inlined, so it may use a private class.
package metrics

private class DefaultSink {
    fun record(name: String) = println(name)
}

internal inline fun <T> timed(name: String, noinline sink: (String) -> Unit = { DefaultSink().record(it) }, block: () -> T): T {
    sink(name)
    return block()
}
