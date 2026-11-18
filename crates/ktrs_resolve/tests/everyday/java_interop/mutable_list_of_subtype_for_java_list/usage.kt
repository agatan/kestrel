// A mutable list of strings is passed to a Java method that takes a list of objects and may add any object to it.
fun record(messages: MutableList<String>, counters: MutableMap<String, Int>) {
    AuditLog.appendMarker(messages)
    AuditLog.appendDefaults(counters)
}
