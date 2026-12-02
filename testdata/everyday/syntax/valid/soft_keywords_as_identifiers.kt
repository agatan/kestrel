// Valid: soft keywords and modifier keywords are ordinary identifiers.
package records

class Record(val data: String, val value: Int, val open: Boolean)

fun describe(record: Record): String {
    val inner = record.data
    val get = record.value
    val set = get + 1
    val by = "by"
    val where = if (record.open) "open" else "closed"
    val import = inner.length
    return "$by $where $set $import"
}
