// The nested sealed hierarchy got a new leaf that is not covered.
package events

sealed class Event
sealed class UserEvent : Event()
class UserCreated(val id: Long) : UserEvent()
class UserDeleted(val id: Long) : UserEvent()
class SystemStarted(val at: Long) : Event()

fun describe(event: Event): String = when (event) {
    is UserCreated -> "created ${event.id}"
    is SystemStarted -> "started at ${event.at}"
}
