// Even an invocation deferred in a lambda default cannot reference a later parameter.
fun read(first: () -> String = { second() }, second: () -> String = { "" }) {}
