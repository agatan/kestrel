// Implicit secondary super calls select class supertypes; interfaces do not need calls.
interface Contract
open class Parent { constructor(); constructor(value: Int) }
class Child : Contract, Parent { constructor() }
open class Generic<T>(val value: T?) { constructor() : this(null) }
class Specialized : Generic<String> { constructor() }
class GenericChild<T> : Generic<T> { constructor() }
class Implementation : Contract { constructor(value: String) }
open class Outer<T> { inner open class Inner }
class Derived : Outer<String>() { inner class Nested : Outer<String>.Inner { constructor() } }
