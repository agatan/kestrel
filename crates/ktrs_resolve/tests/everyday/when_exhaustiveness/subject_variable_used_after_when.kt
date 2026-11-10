// The variable declared in the subject only exists inside the `when`.
package responses

fun fetch(): Int = 200

fun check(): String {
    when (val status = fetch()) {
        200 -> println("ok")
        else -> println("failed")
    }
    return "status $status"
}
