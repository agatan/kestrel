// `main` is not declared `suspend`.
package app

suspend fun migrate(): Int = 3

fun main() {
    val applied = migrate()
    println("applied $applied migrations")
}
