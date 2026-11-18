// Valid: a hidden nested class no longer shadows the top-level class of the same name in `Event::class`.
import kotlin.reflect.KClass

class Event(val name: String)

class LegacyBus {
    @Deprecated("Use the top-level Event", level = DeprecationLevel.HIDDEN)
    class Event(val code: Int)

    val handled: KClass<*> = Event::class
    val nameOf = Event::name
}
