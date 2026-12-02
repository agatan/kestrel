// Valid: two classes with the same simple name, one imported under an alias.
package export

import java.util.Date
import java.sql.Date as SqlDate

fun toSql(date: Date): SqlDate = SqlDate(date.time)
