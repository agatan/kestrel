// The base class constructor got a second parameter; a subclass was not updated.
package jobs

open class Job(val name: String, val priority: Int) {
    open fun run() {}
}

class CleanupJob : Job("cleanup") {
    override fun run() = println("cleaning")
}
