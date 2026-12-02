// The default value comes from a function that returns another type than the parameter.
package paging

fun defaultPageSize(): Long = 50

fun fetch(query: String, pageSize: Int = defaultPageSize(), offset: Int = 0): List<String> =
    List(pageSize) { "$query #${offset + it}" }
