// A value of an inner class of a generic class is used where another type is expected.
package everyday.types

class Table<K> {
    inner class Row<V>(val key: K, val value: V) {
        inner class Cell<S>(val style: S)
    }

    fun row(key: K): Row<String> = Row(key, "")
}

fun <T> describe(item: T): String {
    class Holder<H>(val held: H)
    val holder: Int = Holder(item)
    return holder.toString()
}

fun use(table: Table<Int>) {
    val count: Int = table.row(1)
    val cell: Table<Int>.Row<String>.Cell<Boolean> = table.row(2)
    println("$count $cell")
}
