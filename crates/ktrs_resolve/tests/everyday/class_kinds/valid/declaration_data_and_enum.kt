// Valid property parameters, private enum constructors, nested and companion declarations.
data class Record(val id: Int, var label: String = "")
enum class Choice private constructor(val code: Int) { FIRST(1); companion object { fun first() = FIRST } }
sealed class Root protected constructor(val id: Int) { class Leaf(id: Int) : Root(id) }
class Container { inner class View { inner class Detail }; class Cache; companion object Registry }
fun local(): Int { class Local(val id: Int); val reader = object { fun read() = Local(1).id }; return reader.read() }
