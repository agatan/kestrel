// `email` was made nullable; this use was not adapted.
package contacts

data class Contact(val name: String, val email: String?)

fun normalizedEmails(contacts: List<Contact>): List<String> = contacts.map { it.email.lowercase() }
