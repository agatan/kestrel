// `@param:` is moved from the primary constructor to a parameter of a secondary constructor.
package config

@Target(AnnotationTarget.VALUE_PARAMETER)
annotation class Value(val expression: String)

class MailSettings(val host: String, val port: Int) {
    constructor(@param:Value("\${mail.host}") host: String) : this(host, 25)
}
