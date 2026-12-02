// The parentheses of the constructor call are missing.
package guards

fun guard(ready: Boolean) {
    if (!ready) throw IllegalStateException
}
