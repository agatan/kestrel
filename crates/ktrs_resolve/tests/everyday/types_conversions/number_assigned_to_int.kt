// A Number is not an Int without conversion.
package json

fun readCount(node: Map<String, Number>): Int {
    val count: Int = node.getValue("count")
    return count
}
