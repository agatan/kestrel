// The closing angle bracket of the type arguments is missing.
package grouping

fun byInitial(names: List<String>): Map<Char, List<String> {
    return names.groupBy { it.first() }
}
