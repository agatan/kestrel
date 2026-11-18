// Mistake: `Event::code` names a member of the hidden nested class; the qualifier is the top-level Event.
class Event(val name: String)

class LegacyBus {
    @Deprecated("Use the top-level Event", level = DeprecationLevel.HIDDEN)
    class Event(val code: Int)

    val codeOf = Event::code
}
