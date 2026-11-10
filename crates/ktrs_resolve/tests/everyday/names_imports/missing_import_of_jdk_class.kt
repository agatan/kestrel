// `Duration` is used without importing java.time.Duration.
package scheduling

import java.time.Instant

class Job(val startedAt: Instant, val finishedAt: Instant) {
    fun runtime(): Duration = Duration.between(startedAt, finishedAt)
}
