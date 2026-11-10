// The closing brace of the lambda is missing, the call parenthesis is not.
package events

class EventBus {
    private val handlers = mutableListOf<(String) -> Unit>()

    fun subscribe(handler: (String) -> Unit) {
        handlers.add(handler)
    }

    fun publish(event: String) {
        handlers.forEach { handler -> handler(event)
    }
}
