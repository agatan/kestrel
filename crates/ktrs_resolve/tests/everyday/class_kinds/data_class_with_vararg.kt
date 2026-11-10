// A data class cannot have a vararg parameter.
package tags

data class Tagged(val title: String, vararg val tags: String)
