// Mistake: a Java class extends a private Kotlin class and is then used from Kotlin.
private open class Base {
    fun prepare() {}
}

fun start() {
    val worker = Worker()
    worker.run()
}
