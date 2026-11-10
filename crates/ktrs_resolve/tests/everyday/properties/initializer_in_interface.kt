// Interface properties cannot have a state.
package plugins

interface Plugin {
    val name: String
    val priority: Int = 0
}
