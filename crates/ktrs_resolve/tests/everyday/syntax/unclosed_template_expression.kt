// The closing brace of a string template is missing.
package logging

data class Request(val method: String, val path: String)

fun line(request: Request): String {
    return "${request.method ${request.path}"
}
