// A reference to a function that was renamed, passed by name to an overloaded function.
class Job(val id: Int)

fun schedule(job: Job, onDone: () -> Unit) {}
fun schedule(jobs: List<Job>, onDone: () -> Unit) {}

fun notifyFinished() {}

fun runAll(jobs: List<Job>) {
    schedule(jobs, onDone = ::notifyDone)
    schedule(jobs.first(), ::notifyDone)
    schedule(jobs, ::notifyFinished)
}
