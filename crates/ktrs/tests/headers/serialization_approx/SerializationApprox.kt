package headers.serializationapprox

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

// Not serializable: compared with kotlinc as usual.
class Handler(val name: String) {
    fun handle(envelope: Envelope): Payload = envelope.payload
    val label = name.uppercase()
}
fun describe(payload: Payload): String = payload.toString()
