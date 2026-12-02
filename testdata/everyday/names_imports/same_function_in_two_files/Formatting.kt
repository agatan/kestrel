package util

fun isoDate(year: Int, month: Int, day: Int): String = "$year-$month-$day"

fun money(cents: Long): String = "${cents / 100}.${cents % 100}"
