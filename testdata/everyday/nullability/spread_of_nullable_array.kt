// An optional array of extra arguments is spread without handling null.
fun command(vararg args: String): List<String> = args.toList()

fun build(extra: Array<String>?): List<String> = command("run", *extra)

fun main() {
    println(build(arrayOf("--verbose")))
}
