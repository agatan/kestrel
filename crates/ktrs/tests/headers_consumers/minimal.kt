package headers.consumer

import headers.minimal.Minimal
import headers.minimal.add
import headers.minimal.inferredText
import headers.minimal.inferredNumber

fun consume(value: Minimal): String {
    val number: Int = value.number + add(1, 2) + inferredNumber
    val text: String = inferredText()
    return value.echo(text + number)
}
