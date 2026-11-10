// A bare `return` in a lambda passed to a function that is not inline.
package workers

class Worker {
    fun submit(task: () -> Unit) { task() }
}

fun schedule(worker: Worker, jobs: List<String>) {
    worker.submit {
        if (jobs.isEmpty()) return
        jobs.forEach { println(it) }
    }
}
