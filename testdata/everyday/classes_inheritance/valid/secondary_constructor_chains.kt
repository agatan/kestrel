// Valid: secondary constructors delegating to each other and to the primary or super constructor (no cycle, every chain ends).
package chains

open class View(val context: String, val attrs: Map<String, String>, val style: Int) {
    constructor(context: String) : this(context, emptyMap())
    constructor(context: String, attrs: Map<String, String>) : this(context, attrs, 0)
}

class Button : View {
    constructor(context: String) : super(context)
    constructor(context: String, attrs: Map<String, String>) : super(context, attrs)
    constructor(context: String, attrs: Map<String, String>, style: Int) : super(context, attrs, style)
    constructor() : this("default")
}

class Label(context: String, val text: String) : View(context) {
    constructor(context: String) : this(context, "")
    constructor() : this("default") {
        println(text)
    }
}

open class Plain {
    constructor()
    constructor(n: Int) : this()
}

class PlainChild : Plain {
    constructor()
    constructor(n: Int) : super(n)
    constructor(s: String) : this(s.length)
}

class Standalone {
    val n: Int

    constructor(n: Int) {
        this.n = n
    }

    constructor(text: String) : this(text.length)
}

enum class Unit2(val factor: Double) {
    A(1.0), B;

    constructor() : this(2.0)
}
