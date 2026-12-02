// The declared function type takes one argument, the lambda two.
package callbacks

class Button {
    var onClick: (String) -> Unit = { id, timestamp -> println("$id at $timestamp") }
}
