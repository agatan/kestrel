// The Java interface has two abstract methods and cannot be implemented by a lambda.
package app

import legacy.Callback

fun logging(): Callback = Callback { result -> println(result) }
