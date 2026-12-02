// The overridden method is abstract: there is nothing to call.
package lifecycle

abstract class Component {
    abstract fun start()
}

class HttpServer : Component() {
    override fun start() {
        super.start()
        println("listening")
    }
}
