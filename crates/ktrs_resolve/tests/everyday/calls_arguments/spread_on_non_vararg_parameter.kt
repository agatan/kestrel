// The parameter is an Array, not a vararg; the spread operator is wrong here.
package cli

fun run(arguments: Array<String>): Int = arguments.size

fun main(args: Array<String>) {
    run(*args)
}
