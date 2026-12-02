// Valid: a lambda whose expected type has context parameters (`context(Session) Job.() -> Unit`) can call functions that need that context, and pass it on.
package jobs

class Session(val user: String)

context(session: Session)
fun audit(message: String): String = "${session.user}: $message"

class Job(val name: String) {
    context(_: Session)
    val owner: String
        get() = audit(name)

    fun runWith(session: Session, block: context(Session) Job.() -> Unit) {
        context(session) {
            block()
        }
    }
}

fun <T> withSession(block: context(Session) () -> T): T = with(Session("system")) { block() }

fun schedule(job: Job) {
    job.runWith(Session("admin")) {
        println(audit("started $name") + owner)
    }
    val line = withSession { audit("scheduled ${job.name}") }
    println(line)
}
