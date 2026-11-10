// A parameter was inserted without a separating comma.
package mail

fun send(to: String, subject: String body: String): Boolean {
    return to.isNotBlank() && subject.isNotBlank() && body.isNotBlank()
}
