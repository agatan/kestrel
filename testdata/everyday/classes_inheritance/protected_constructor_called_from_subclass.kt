// A protected constructor may be used for a super call, not to create another instance.
package nodes

open class Node protected constructor(val id: Int) {
    fun sibling(): Node = Node(id + 1)
}

class Leaf(id: Int) : Node(id) {
    fun parent(): Node = Node(id / 2)
}
