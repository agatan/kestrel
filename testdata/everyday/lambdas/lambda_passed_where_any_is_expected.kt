// A lambda passed where `Any` is expected gets no parameter types from it.
package events

fun publish(payload: Any) {
    println(payload)
}

fun send() {
    publish { event -> println(event) }
}
