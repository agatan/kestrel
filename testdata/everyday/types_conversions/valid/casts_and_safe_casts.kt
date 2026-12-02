// Valid: explicit casts, safe casts with elvis, checks against generic types with star.
package session

class Session(private val attributes: Map<String, Any>) {
    fun userName(): String = attributes.getValue("user") as String

    fun visits(): Int = attributes["visits"] as? Int ?: 0

    fun roles(): List<String> = (attributes["roles"] as? List<*>)?.filterIsInstance<String>() ?: emptyList()

    fun count(key: String): Long = (attributes[key] as Number).toLong()
}
