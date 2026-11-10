// Valid: lambdas of inline functions inherit the suspend context.
package pipelines

suspend fun enrich(line: String): String = line.trim()

inline fun <T> measure(block: () -> T): T = block()

suspend fun run(lines: List<String>): List<String> {
    val enriched = lines.map { enrich(it) }
    lines.forEach { enrich(it) }
    val first = lines.firstOrNull()?.let { enrich(it) }
    val measured = measure { enrich("x") }
    repeat(2) { enrich("again") }
    return with(lines) { enriched + listOfNotNull(first) + measured + enrich(last()) }
}
