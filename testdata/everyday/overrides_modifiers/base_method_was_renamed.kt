// The base method was renamed to `onStart`; a subclass still overrides the old name.
package lifecycle

open class Component {
    open fun onStart() {}
    open fun onStop() {}
}

class Server : Component() {
    override fun start() {
        println("listening")
    }
}
