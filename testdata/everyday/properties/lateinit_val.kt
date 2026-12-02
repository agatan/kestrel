// `lateinit` needs a `var`.
package services

class Clock

class ReportService {
    lateinit val clock: Clock
}
