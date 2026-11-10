// Valid: trailing lambdas, labels, destructuring parameters, anonymous functions.
package events

fun forms(pairs: List<Pair<String, Int>>): Int {
    val lengths = pairs.map { (name, _) -> name.length }
    val total = pairs.fold(0) { acc, (_, count) -> acc + count }
    pairs.forEach loop@{ if (it.second == 0) return@loop }
    val doubled = lengths.map(fun(x: Int): Int { return x * 2 })
    run { }
    return total + doubled.sum()
}
