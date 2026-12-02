// An inner class needs an instance of its outer class.
package trees

class Tree(val name: String) {
    inner class Branch(val length: Int) {
        fun describe(): String = "$name: $length"
    }
}

fun branch(): Tree.Branch = Tree.Branch(3)
