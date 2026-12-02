// Valid: an inner class uses the outer instance; a nested class is created without one.
package trees

class Tree(val name: String) {
    inner class Branch(val length: Int) {
        fun describe(): String = "$name: $length (${this@Tree.name})"
    }

    class Leaf(val color: String) {
        fun describe(tree: Tree): String = "$color leaf of ${tree.name}"
    }

    fun grow(): Branch = Branch(1)
}

val branch: Tree.Branch = Tree("oak").Branch(3)
val leaf = Tree.Leaf("green")
