// Valid: properties that need no initializer: getters without backing field, lateinit, abstract, delegated, in interfaces.
package views

interface Named {
    val name: String
    val shortName: String get() = name.take(3)
}

abstract class View : Named {
    abstract val id: Int
    lateinit var parent: View
    val depth: Int
        get() = if (::parent.isInitialized) parent.depth + 1 else 0
    var title: String
        get() = name.uppercase()
        set(value) { println(value) }
    val children by lazy { mutableListOf<View>() }
    open val visible: Boolean get() = true
}

class Label(override val id: Int, override val name: String) : View() {
    override val visible: Boolean = name.isNotEmpty()
}

val String.initial: Char get() = first()

var counter: Int = 0
    get() = field + 1
