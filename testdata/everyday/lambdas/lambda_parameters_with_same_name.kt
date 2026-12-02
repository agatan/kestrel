// Both parameters of a lambda and of an anonymous function carry the same name after a copy-paste.
fun combine(values: Map<String, Int>): Int {
    var sum = 0
    values.forEach { key, key -> sum += key }
    val add = fun(left: Int, left: Int): Int = left + left
    return add(sum, sum)
}
