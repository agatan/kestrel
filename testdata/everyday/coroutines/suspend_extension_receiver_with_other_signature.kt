// Mistake: the function reference takes no parameter; the suspend extension receiver needs one.
fun (suspend (Int) -> String).retried(times: Int): suspend (Int) -> String = this

fun describe(): String = "none"

val retriedDescribe = (::describe).retried(3)
