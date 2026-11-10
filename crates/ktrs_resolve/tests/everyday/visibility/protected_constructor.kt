// A protected constructor is only callable from subclasses.
package events

open class Event protected constructor(val name: String)

class UserCreated : Event("user.created")

fun custom(name: String): Event = Event(name)
