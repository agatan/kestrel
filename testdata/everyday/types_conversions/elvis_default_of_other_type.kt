// The default of the elvis operator has another type than the value.
package settings

fun timeout(values: Map<String, Int>): Int = values["timeout"] ?: "30"
