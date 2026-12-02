// A named Java module only sees the JDK modules it requires: `java.sql` is not one of them.
package com.example.reports

import java.util.logging.Logger

class Reports(private val connection: java.sql.Connection) {
    private val logger = Logger.getLogger("reports")

    fun count(): Int {
        logger.info("counting")
        return connection.createStatement().executeQuery("select count(*) from report").getInt(1)
    }
}
