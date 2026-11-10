// The constant `ARCHIVED` was removed from the Java enum.
package app

import legacy.Status

fun isClosed(status: Status): Boolean = status == Status.CLOSED || status == Status.ARCHIVED
