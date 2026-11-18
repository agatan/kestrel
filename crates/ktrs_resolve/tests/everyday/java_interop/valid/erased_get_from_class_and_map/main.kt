// Valid: get(Object) of a Java class is one override of an abstract class method and Map.get(K).
class Settings : LookupMap<String, Int>()

fun port(settings: Settings): Int = settings["port"] ?: 8080
