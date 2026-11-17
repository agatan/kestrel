// Valid: a regular function value or reference is the receiver of an extension on a suspend function type.
fun (suspend () -> Unit).named(name: String): Pair<String, suspend () -> Unit> = name to this

fun refresh() {}

fun tasks(cleanup: () -> Unit): List<Pair<String, suspend () -> Unit>> =
    listOf((::refresh).named("refresh"), cleanup.named("cleanup"), with(cleanup) { named("again") })
