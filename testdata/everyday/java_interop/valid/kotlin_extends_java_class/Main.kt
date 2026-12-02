// Valid: a Kotlin class extends a Java class, calls its protected members and constructors.
package app

import legacy.BaseJob

class CleanupJob(name: String) : BaseJob(name), Runnable {
    constructor() : this("cleanup")

    override fun run() {
        log("running $name")
        attempts++
    }

    override fun priority(): Int = super.priority() + 1
}

val job: BaseJob = CleanupJob()
