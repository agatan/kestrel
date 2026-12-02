// Valid look-alike: the explicit field has a subtype of the property type and a matching initializer.
class Registry {
    val names: List<String>
        field: MutableList<String> = mutableListOf()

    val ids: List<Int>
        field = mutableListOf()

    fun add(name: String, id: Int) {
        names.add(name)
        ids.add(id)
    }
}
