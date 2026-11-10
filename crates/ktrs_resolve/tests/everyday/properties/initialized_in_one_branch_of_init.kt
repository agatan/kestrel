// The `init` block assigns the property only when the condition holds.
package tenants

class Tenant(name: String?) {
    val displayName: String

    init {
        if (name != null) {
            displayName = name.trim()
        }
    }
}
