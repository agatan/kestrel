// Valid: a chain continued on the next lines with leading dots and operators at line ends.
package search

data class Hit(val title: String, val score: Double)

fun topTitles(hits: List<Hit>): List<String> =
    hits
        .filter { it.score > 0.5 }
        .sortedByDescending { it.score }
        .map { it.title }

fun weight(hit: Hit): Double =
    hit.score *
        2 +
        1
