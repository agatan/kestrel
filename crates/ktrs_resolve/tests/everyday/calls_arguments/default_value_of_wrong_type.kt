// The default value does not have the type of its parameter.
package paging

fun page(items: List<String>, offset: Int = 0, limit: Int = "20"): List<String> = items.drop(offset).take(limit)
