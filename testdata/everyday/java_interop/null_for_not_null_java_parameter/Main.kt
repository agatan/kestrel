// The Java parameter is annotated as not-null.
package app

import legacy.Greeter

fun greet(greeter: Greeter): String = greeter.greet(null)
