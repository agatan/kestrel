// Valid: null checks on locals, parameters and `val` properties; `&&` and `||` chains.
package names

class Person(val first: String?, val last: String?)

fun initials(person: Person): String {
    if (person.first != null && person.last != null) {
        return person.first.take(1) + person.last.take(1)
    }
    var nickname: String? = person.first
    if (nickname == null) {
        nickname = "?"
    }
    val length = nickname.length
    val last = person.last
    return if (last == null || last.isEmpty()) nickname else last.take(length)
}
