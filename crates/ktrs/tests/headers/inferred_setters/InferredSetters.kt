package headers.inferredsetters

class Counter {
    @Volatile
    var done = false
        private set
    var count = 0
        internal set
    var label = "x"
        protected set
    var items = mutableListOf<String>()
        private set
    fun finish() { done = true }
}
open class Tracker(start: Long) {
    var value = start
        private set
}
private class Hidden {
    var flag = false
        private set
}
var topLevel = 1
    private set
sealed class Kind {
    private class Secret(val code: Int) : Kind() { fun reveal(): Int = code }
    class Open : Kind()
}
sealed interface Shape {
    private interface Hidden : Shape
    private object Nothing : Shape
}
class Holder { private class NotKept; private interface AlsoNot }
