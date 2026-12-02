// `=` instead of `==` in a condition.
package state

class Machine {
    var state = "idle"

    fun isRunning(): Boolean {
        if (state = "running") {
            return true
        }
        return false
    }
}
