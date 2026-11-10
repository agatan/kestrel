// The Java idiom of assigning inside the loop condition.
package io

import java.io.BufferedReader

fun countLines(reader: BufferedReader): Int {
    var count = 0
    var line: String?
    while ((line = reader.readLine()) != null) {
        count++
    }
    return count
}
