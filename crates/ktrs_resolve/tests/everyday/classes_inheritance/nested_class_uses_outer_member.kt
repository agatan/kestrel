// A nested class (not `inner`) has no access to the members of the outer instance.
package trees.leaves

class Tree(val name: String) {
    class Leaf(val color: String) {
        fun describe(): String = "$color leaf of $name"
    }
}
