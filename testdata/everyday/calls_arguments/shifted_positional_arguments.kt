// A parameter was inserted in the middle; positional arguments now land on the wrong parameters.
package events

class Event(val name: String, val priority: Int, val payload: String, val timestamp: Long)

fun userCreated(now: Long): Event = Event("user.created", "{}", now)
