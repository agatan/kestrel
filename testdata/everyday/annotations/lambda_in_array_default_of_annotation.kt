// The default value of an annotation's array parameter is an array literal holding a lambda.
annotation class Retry(val delays: IntArray = [{ 100 }])

@Retry
fun fetch(): String = "ok"
