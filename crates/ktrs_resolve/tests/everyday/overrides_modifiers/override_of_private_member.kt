// A private base member is not visible to subclasses and cannot be overridden.
package reports

open class Report {
    private fun title(): String = "Report"
    fun render(): String = title()
}

class MonthlyReport : Report() {
    override fun title(): String = "Monthly report"
}
