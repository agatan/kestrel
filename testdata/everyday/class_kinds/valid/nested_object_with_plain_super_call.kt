// Valid look-alike: nested objects pass constants, another object's members or their own class reference.
open class Limit(val max: Int, val label: String) {
    companion object : Limit(100, "default")

    object Unbounded : Limit(Int.MAX_VALUE, Unbounded::class.simpleName ?: "unbounded")

    object Half : Limit(Unbounded.max / 2, "half")
}
