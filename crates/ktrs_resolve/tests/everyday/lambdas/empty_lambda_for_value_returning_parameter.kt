// An empty lambda is passed where the callback has to return a value.
package everyday.lambdas

class Row(val id: Int, val title: String)

fun render(rows: List<Row>, label: (Row) -> String): List<String> = rows.map(label)

fun <T> pick(rows: List<Row>, key: (Row) -> T): List<T> = rows.map(key)

fun titles(rows: List<Row>): List<String> {
    val plain = render(rows) {}
    val picked = pick<String>(rows) { }
    return plain + picked
}
