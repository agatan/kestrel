// Two imports bring the same simple name into the file.
package export

import java.sql.Date
import java.util.Date

fun stamp(): Date = Date()
