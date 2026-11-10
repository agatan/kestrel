// `+` on a nullable Int.
package stats

class Visit(val durationSeconds: Int?)

fun totalDuration(visits: List<Visit>): Int {
    var total = 0
    for (visit in visits) {
        total = visit.durationSeconds + total
    }
    return total
}
