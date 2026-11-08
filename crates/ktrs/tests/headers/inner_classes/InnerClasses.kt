package headers.innerclasses

class Tree<T>(val root: T) {
    inner class Node(val value: T) {
        inner class Leaf(val depth: Int) { fun path(): List<T> = listOf(root, value) }
        fun parent(): Tree<T> = this@Tree
    }
    class Static(val count: Int) { class Deeper }
    private inner class Hidden
    protected class Guarded
    internal class Module
    interface Visitor<R> { fun visit(node: Tree<*>.Node): R }
    enum class Kind { A, B }
    object Constants { const val DEPTH = 3 }
    fun node(value: T): Node = Node(value)
}
interface Outer {
    class InInterface(val x: Int)
    interface NestedInterface
}
class Plain {
    inner class Child(val name: String, val index: Int = 0)
    companion object { class InCompanion }
}
