// The argument written on the outer class of an inner type must satisfy the outer class's bound.
class Table<K : Any> {
    inner class Row<V>(val key: K, val value: V)

    fun row(key: K): Row<String> = Row(key, key.toString())
}

fun describe(row: Table<Int>.Row<String>): String = "${row.key}=${row.value}"

fun describeNullable(row: Table<Int?>.Row<String>): String = "${row.key}=${row.value}"
