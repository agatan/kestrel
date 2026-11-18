// Looks like a mutable collection of a subtype passed to Java, but each argument is read-only, exact, projected or raw on the Java side.
fun record(messages: List<String>, mutable: MutableList<String>, anything: MutableList<Any>, values: MutableMap<String, Any>) {
    AuditLog.appendMarker(messages)
    AuditLog.appendMarker(anything)
    AuditLog.appendMarker(arrayListOf<Any>("a"))
    AuditLog.count(mutable)
    AuditLog.appendDefaults(values)
    AuditLog.addAll(mutable, messages)
    AuditLog.raw(mutable)
}
