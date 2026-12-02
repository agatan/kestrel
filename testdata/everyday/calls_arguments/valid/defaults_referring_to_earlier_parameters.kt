// Valid: a default value may use parameters declared before it.
package ranges

fun window(end: Int = 100, start: Int = end - 10, step: Int = if (end > start) 1 else -1): IntProgression = start..end step step

class Page(val offset: Int = 0, val limit: Int = 20, val end: Int = offset + limit)

val default = window()
val custom = Page(limit = 50)
