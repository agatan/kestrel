// Valid: an inner class of a generic superclass used by its simple name in a subclass (super call, local type, call).
package trees

open class Tree<T : Any>(val root: T) {
    open inner class Node(val value: T) {
        fun orRoot(other: T?): T = other ?: value
    }

    open inner class Tagged<L : T>(val label: L) {
        fun pair(): Pair<T, L> = root to label
    }
}

class NameTree : Tree<String>("root") {
    inner class Leaf(name: String) : Node(name) {
        fun length(): Int = orRoot(null).length
    }

    inner class Upper(label: String) : Tagged<String>(label.uppercase())

    val top: Node = Node("top")

    fun lengths(): Int {
        val first: Node = Node("first")
        val all: List<Node> = listOf(first, top, Leaf("leaf"))
        return all.sumOf { it.value.length } + Tagged("tag").pair().second.length
    }

    fun describe(node: Node): String = node.value.uppercase()
}

fun describeAll(tree: NameTree): String = tree.describe(tree.top) + tree.Node("extra").value.length + tree.Upper("u").pair().first
