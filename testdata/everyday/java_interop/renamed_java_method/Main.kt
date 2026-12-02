// The Java method was renamed to `findByEmail`; the Kotlin caller uses the old name.
package app

import legacy.CustomerDao

fun exists(dao: CustomerDao, email: String): Boolean = dao.lookup(email) != null
