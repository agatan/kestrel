// Valid: ranges, progressions, indices, strings, arrays, maps and iterators in `for`.
package repeating

fun demo(count: Int, text: String, table: Map<String, List<Int>>, numbers: IntArray, source: Iterator<String>): Int {
    var total = 0
    for (i in 0 until count) total += i
    for (i in 0..<count) total += i
    for (i in count downTo 1 step 2) total += i
    for (i in numbers.indices) total += numbers[i]
    for (c in text) total += c.code
    for (c in 'a'..'e') total += c.code
    for (entry in table) total += entry.value.size
    for (line in source) total += line.length
    for (x in generateSequence(1) { it * 2 }.take(3)) total += x
    for (l in 1L..3L) total += l.toInt()
    return total
}
