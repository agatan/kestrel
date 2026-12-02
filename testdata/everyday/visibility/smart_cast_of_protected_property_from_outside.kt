// A protected property is read from outside the class after a type check: only the visibility
// error is reported, the smart cast still applies.
open class Job {
    protected val result: Any? = 42
}

fun report(job: Job) {
    if (job.result is Int) println(job.result + 1)
}

fun main() {
    report(Job())
}
