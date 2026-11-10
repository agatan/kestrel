// The lambda ends with an assignment, which is not a value.
package counters

fun counter(): () -> Int {
    var count = 0
    return { count += 1 }
}
