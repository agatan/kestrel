// Mistake: an object nested in its own superclass passes its own members to the super constructor.
open class Limit(val max: Int, val label: String) {
    companion object : Limit(max, Companion.label)

    object Unbounded : Limit(Unbounded.max, "unbounded")
}
