package headers.serializationapprox

import kotlinx.serialization.KSerializer
import kotlinx.serialization.Serializable

// kotlinc -Xheader-mode 2.4.21 crashes in the serialization plugin for @Serializable classes
// with default property values, so these have none.
@Serializable
data class Payload(val id: Long, val tags: List<String>)

@Serializable
class Envelope(val payload: Payload) {
    companion object {
        fun wrap(id: Long): Envelope = Envelope(Payload(id, emptyList()))
    }
}

@Serializable
class Page<T>(val items: List<T>, val next: String?)

@Serializable
class Keyed<K, V>(val key: K, val value: V)

@Serializable
enum class Status { ACTIVE, CLOSED }

@Serializable
sealed class Event {
    @Serializable
    data class Opened(val at: Long) : Event()
}

@Serializable
object Marker

// Not serializable: compared with kotlinc as usual; inferred types from serializer().
class Handler(val name: String) {
    fun handle(envelope: Envelope): Payload = envelope.payload
    val label = name.uppercase()
    val payloads = Payload.serializer()
    val pages = Page.serializer(Payload.serializer())
}
val markerSerializer = Marker.serializer()
val explicit: KSerializer<Status> = Status.serializer()
fun describe(payload: Payload): String = payload.toString()
