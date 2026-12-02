// Valid: with `*` for S, the Java bound `P extends Plugin<S>` is `Plugin<*>`.
fun register(type: PluginType<Plugin<*>, *>): String = type.toString()

fun registerAll(types: List<PluginType<Plugin<*>, *>>): List<String> = types.map(::register)
