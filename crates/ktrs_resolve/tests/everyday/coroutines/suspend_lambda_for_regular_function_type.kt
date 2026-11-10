// A `suspend` lambda is assigned to a regular function type.
package handlers

class Handlers {
    var onClose: () -> Unit = suspend { println("closed") }
}
