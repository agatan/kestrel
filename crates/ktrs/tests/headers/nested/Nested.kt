package headers.nested

class Outer<T>(val value: T) {
    class Nested(val number: Int)
    inner class Inner(val label: String) { fun outerValue(): T = value }
    companion object Named { fun name(): String = "named" }
    private class Hidden
}
interface Parent { class Child }
