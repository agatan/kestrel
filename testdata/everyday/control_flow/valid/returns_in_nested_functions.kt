// Valid: `return` in anonymous functions, local functions, object members and labeled lambdas of non-inline callers.
package workers

class Worker {
    fun submit(task: () -> Unit) { task() }
    fun <T> compute(task: () -> T): T = task()
}

fun schedule(worker: Worker, jobs: List<String>): Int {
    worker.submit(fun() {
        if (jobs.isEmpty()) return
        println(jobs)
    })
    worker.submit {
        if (jobs.isEmpty()) return@submit
        println(jobs)
    }
    val size = worker.compute label@{
        if (jobs.isEmpty()) return@label 0
        jobs.size
    }
    fun local(): Int {
        if (size > 3) return 3
        return size
    }
    val runnable = object : Runnable {
        override fun run() {
            if (jobs.isEmpty()) return
            println(local())
        }
    }
    runnable.run()
    jobs.forEach { if (it == "stop") return -1 }
    return run { if (size == 0) return@run 0 else size } + run inner@{ return@inner 1 }
}
