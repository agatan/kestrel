// Valid, with a warning: a blank margin prefix makes trimMargin throw at run time.
package report

fun header(): String =
    """
    |Name  Score
    |----  -----
    """.trimMargin(" ")
