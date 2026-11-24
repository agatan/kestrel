// @Synchronized cannot guard a suspend lambda: the lock would be held across suspensions.
package jobs

fun schedule(block: suspend () -> Unit) {}

val job = schedule(@Synchronized { })
