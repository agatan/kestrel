// A subclass calls a private method of its base class.
package workers

open class Worker {
    private fun log(message: String) = println(message)

    open fun run() = log("run")
}

class RetryingWorker : Worker() {
    override fun run() {
        log("retry")
        super.run()
    }
}
