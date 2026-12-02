package util

private fun pad(value: Int): String = value.toString().padStart(2, '0')

fun isoTime(hour: Int, minute: Int): String = "${pad(hour)}:${pad(minute)}"

fun stamp(): String = isoDate(2024, 1, 31) + "T" + isoTime(9, 5)
