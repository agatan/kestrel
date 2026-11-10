// The Java interface got a second abstract method; the Kotlin implementation was not updated.
package app

import legacy.EventListener

class LoggingListener : EventListener {
    override fun onEvent(name: String) = println(name)
}
