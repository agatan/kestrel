// Interfaces cannot call a superclass constructor.
open class Parent
interface Invalid : Parent()
