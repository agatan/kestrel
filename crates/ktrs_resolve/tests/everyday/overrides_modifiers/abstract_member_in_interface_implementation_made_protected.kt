// A public abstract member is implemented as protected.
package tasks

abstract class Task {
    abstract fun run()
}

class Cleanup : Task() {
    protected override fun run() {}
}
