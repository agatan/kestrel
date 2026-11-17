// `!!` on a value the code just found to be null: the value is smart cast to `Nothing?`, but the
// members of its declared type still resolve (the call throws at run time).
fun requireName(name: String?): Int {
    if (name == null) {
        return name!!.length
    }
    return name.length
}

fun firstLength(values: List<String?>): Int {
    val first = values.firstOrNull()
    first ?: first!!.trim()
    return first.length
}

fun main() {
    println(requireName("a"))
    println(firstLength(listOf("bc")))
}
