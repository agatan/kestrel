// A reference to a suspend function is passed where a regular function type is expected.
package pipelines

suspend fun enrich(line: String): String = line.trim()

fun transformAll(lines: List<String>, transform: (String) -> String): List<String> = lines.map(transform)

fun run(lines: List<String>): List<String> = transformAll(lines, ::enrich)
