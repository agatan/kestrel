// The Java method takes a String id; the override takes a Long.
package app

import legacy.Handler

class AuditHandler : Handler() {
    override fun handle(id: Long): Boolean = id > 0
}
