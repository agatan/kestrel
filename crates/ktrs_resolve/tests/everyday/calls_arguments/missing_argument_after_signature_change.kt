// `send` got a new required parameter; this caller was not updated.
package mail

class Mailer {
    fun send(to: String, subject: String, body: String, replyTo: String): Boolean = to.isNotEmpty()
}

class WelcomeFlow(private val mailer: Mailer) {
    fun welcome(address: String): Boolean = mailer.send(address, "Welcome", "Thanks for signing up.")
}
