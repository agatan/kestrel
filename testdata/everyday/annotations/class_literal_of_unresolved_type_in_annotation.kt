// A class literal of a type that does not resolve is not a constant annotation argument.
import kotlin.reflect.KClass

annotation class Handles(val type: KClass<*>)

@Handles(MissingEvent::class)
fun onEvent() {}
