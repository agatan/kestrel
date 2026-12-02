// The surrounding loop was replaced by an `if`; the `break` stayed.
package queue

fun process(jobs: ArrayDeque<String>) {
    if (jobs.isNotEmpty()) {
        val job = jobs.removeFirst()
        if (job == "stop") break
        println(job)
    }
}
