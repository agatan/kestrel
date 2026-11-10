// A Boolean? is used as a condition.
package features

class Flags(private val values: Map<String, Boolean>) {
    fun isEnabled(name: String): Boolean {
        if (values[name]) {
            return true
        }
        return false
    }
}
