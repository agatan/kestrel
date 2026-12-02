// The interface method is `suspend`; the implementation is not.
package gateways.mail

interface MailGateway {
    suspend fun send(to: String, body: String): Boolean
}

class SmtpGateway : MailGateway {
    override fun send(to: String, body: String): Boolean = to.isNotEmpty()
}
