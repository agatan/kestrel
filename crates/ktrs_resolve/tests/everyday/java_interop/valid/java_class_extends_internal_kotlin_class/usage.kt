// Valid look-alike: the Kotlin base class is internal, not private.
internal open class Base {
    fun prepare() {}
}

internal fun start() {
    val worker = Worker()
    worker.run()
    worker.prepare()
}
