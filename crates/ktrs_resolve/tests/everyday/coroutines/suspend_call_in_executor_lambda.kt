// The lambda is converted to a Java Runnable, which cannot suspend.
package executors

import java.util.concurrent.Executor

suspend fun flush(buffer: MutableList<String>) {
    buffer.clear()
}

suspend fun flushLater(executor: Executor, buffer: MutableList<String>) {
    executor.execute { flush(buffer) }
}
