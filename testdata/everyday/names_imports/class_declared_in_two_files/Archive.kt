package everyday.billing

class Invoice(val number: Int, val archived: Boolean)

private class Draft

fun latest(): Invoice = Invoice(1, true)
