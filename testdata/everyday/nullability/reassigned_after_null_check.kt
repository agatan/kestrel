// The variable is reassigned with a nullable value after the check.
package tokens

fun nextToken(input: Iterator<String?>): Int {
    var token = input.next()
    if (token != null) {
        token = input.next()
        return token.length
    }
    return 0
}
