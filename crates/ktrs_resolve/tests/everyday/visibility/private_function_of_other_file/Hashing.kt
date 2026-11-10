package security

private fun salt(): String = "pepper"

fun hash(password: String): Int = (password + salt()).hashCode()
