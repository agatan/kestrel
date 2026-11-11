annotation class Node(val children: Array<Node>)
annotation class Leaves(vararg val children: Leaves)
annotation class Container { annotation class Nested(val value: Int); enum class Choice { ONE }; companion object { const val VERSION = 1 } }
