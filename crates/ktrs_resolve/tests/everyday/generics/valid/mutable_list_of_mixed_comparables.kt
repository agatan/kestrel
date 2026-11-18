// Valid: a MutableList of String, Int and Boolean elements is MutableList<Comparable<*> & Serializable>, not an out-projection.
fun row(id: Int, name: String, active: Boolean): MutableList<out Any> {
    val cells = mutableListOf(name, id, active)
    cells[0] = "renamed"
    cells.add(id + 1)
    return cells
}
