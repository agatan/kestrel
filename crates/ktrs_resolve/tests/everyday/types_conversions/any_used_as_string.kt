// A value of type Any is passed on without a cast.
package session

class Session(private val attributes: Map<String, Any>) {
    fun userName(): String = greet(attributes.getValue("user"))

    private fun greet(name: String): String = "Hello, $name"
}
