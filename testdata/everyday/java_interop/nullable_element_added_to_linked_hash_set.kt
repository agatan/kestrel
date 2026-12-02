// A nickname that may be missing is added to a LinkedHashSet<String>; the `add` it inherits from HashSet takes a non-null `String`.
package people

fun nicknames(users: List<Pair<String, String?>>): Set<String> {
    val seen = java.util.LinkedHashSet<String>()
    for ((_, nickname) in users) {
        seen.add(nickname)
    }
    return seen
}
