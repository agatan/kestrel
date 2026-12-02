// An object cannot have abstract members.
package defaults

object Defaults {
    abstract val timeoutSeconds: Int
    val retries = 3
}
