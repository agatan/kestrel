// Classes are final by default; the base class is not `open`.
package notifications

class Notifier(val channel: String) {
    fun send(message: String) = println("[$channel] $message")
}

class SmsNotifier : Notifier("sms")
