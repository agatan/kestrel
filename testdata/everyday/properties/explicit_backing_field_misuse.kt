// Mistake: an explicit backing field with an initializer of another type, and @JvmField on a property with an explicit field.
class Registry {
    val names: List<String>
        field: MutableList<String> = "none"

    @JvmField
    val ids: List<Int>
        field = mutableListOf()
}
