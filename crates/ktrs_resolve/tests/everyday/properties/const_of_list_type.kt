// Only primitives and String can be `const`.
package http

object Methods {
    const val GET = "GET"
    const val SAFE = listOf("GET", "HEAD")
}
