// A secondary-constructor-only class initializes its superclass in each secondary.
open class Parent
class Invalid : Parent() { constructor(id: Int) : super() }
