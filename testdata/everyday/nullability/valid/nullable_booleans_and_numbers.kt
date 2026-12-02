// Valid: Boolean? compared with true, Int? with elvis, equality of nullable and non-null.
package features

class Flags(private val values: Map<String, Boolean>, private val limits: Map<String, Int>) {
    fun isEnabled(name: String): Boolean = values[name] == true

    fun isDisabled(name: String): Boolean = values[name] != true

    fun limit(name: String): Int = (limits[name] ?: 0) + 1

    fun isUnlimited(name: String): Boolean = limits[name] == null || limits[name] == -1
}
