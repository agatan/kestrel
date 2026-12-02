// Valid: `+=` on a `val` MutableList (plusAssign) and on a `var` List (plus); indexed assignment on mutable collections.
package collecting

fun demo(values: List<Int>): Int {
    val mutable = mutableListOf<Int>()
    var readOnly = listOf<Int>()
    val counts = HashMap<String, Int>()
    val array = IntArray(3)
    val builder = StringBuilder("abc")
    for (value in values) {
        mutable += value
        readOnly += value
        readOnly = readOnly + value
        counts["all"] = (counts["all"] ?: 0) + 1
        counts.merge("sum", value, Int::plus)
    }
    mutable[0] = 1
    array[0] += mutable[0]
    builder[0] = 'x'
    var text = "a"
    text += 1
    return readOnly.size + array[0] + counts.getValue("all") + text.length
}
