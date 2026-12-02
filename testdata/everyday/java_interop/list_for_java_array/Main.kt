// The Java method takes a String array, not a List.
package app

import legacy.Cli

fun run(): Int = Cli.run(listOf("--verbose", "build"))
