// Valid: the type arguments of the outer classes are part of the receiver type of `Outer<A>.Inner<B>::member`.
class Table<R> {
    inner class Column<V>(val name: String) {
        inner class Cell(val value: V)
    }
}

fun Table<Int>.Column<String>.describe(): String = name

fun Table<Int>.Column<String>.Cell.render(): String = value

val describe: (Table<Int>.Column<String>) -> String = Table<Int>.Column<String>::describe
val render: (Table<Int>.Column<String>.Cell) -> String = Table<Int>.Column<String>.Cell::render
val nameOf = Table<Int>.Column<String>::name
