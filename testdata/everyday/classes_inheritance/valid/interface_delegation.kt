// Valid: interfaces implemented by delegation, with one member overridden.
package wrappers

interface Engine {
    fun start(): String
    fun stop(): String
}

class Diesel : Engine {
    override fun start() = "diesel on"
    override fun stop() = "diesel off"
}

class Car(private val engine: Engine) : Engine by engine {
    override fun stop(): String = "car: " + engine.stop()
}

class CountingList<T>(private val inner: MutableList<T> = ArrayList()) : MutableList<T> by inner {
    var added = 0
    override fun add(element: T): Boolean {
        added++
        return inner.add(element)
    }
}
