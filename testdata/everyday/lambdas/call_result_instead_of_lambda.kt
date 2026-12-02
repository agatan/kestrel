// The call is evaluated and its result passed, instead of a lambda.
package tracing

fun trace(message: String) = println(message)

fun traceAll(messages: List<String>) {
    messages.forEach(trace("item"))
}
