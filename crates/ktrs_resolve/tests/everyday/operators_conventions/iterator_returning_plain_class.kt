// The `iterator()` operator returns a class that has `next()` but no `hasNext()`.
package streams

class Cursor(private var position: Int) {
    operator fun next(): Int = position++
}

class Numbers {
    operator fun iterator(): Cursor = Cursor(0)
}

fun firstNumbers(numbers: Numbers) {
    for (number in numbers) {
        if (number > 3) break
        println(number)
    }
}
