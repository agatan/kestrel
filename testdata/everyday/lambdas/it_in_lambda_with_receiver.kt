// `buildString` passes the builder as receiver, not as `it`.
package rendering

fun render(items: List<String>): String = buildString {
    for (item in items) {
        it.append(item).append('\n')
    }
}
