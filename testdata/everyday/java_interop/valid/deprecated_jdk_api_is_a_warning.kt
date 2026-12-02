// Valid: deprecated JDK constructors and members are only warnings.
package dates

import java.util.Date

fun year(): Int {
    val date = Date(2024, 1, 1)
    return date.year + 1900
}
