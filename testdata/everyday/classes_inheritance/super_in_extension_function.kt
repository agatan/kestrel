// The method was moved out of the class into an extension, where `super` does not exist.
package servers

open class Service {
    open fun stop() {}
}

class Server : Service()

fun Server.restart() {
    super.stop()
    println("restarted")
}
