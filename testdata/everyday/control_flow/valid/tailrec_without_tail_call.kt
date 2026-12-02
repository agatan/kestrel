// `tailrec` on a function whose recursive call is not the last operation: kotlinc only warns.
package math

tailrec fun factorial(n: Long): Long = if (n <= 1) 1 else n * factorial(n - 1)

tailrec fun gcd(a: Long, b: Long): Long = if (b == 0L) a else gcd(b, a % b)
