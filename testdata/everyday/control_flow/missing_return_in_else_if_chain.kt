// The chain of conditions has no final `else`, so the function can fall off its end.
package tariffs

fun fee(weightGrams: Int): Long {
    if (weightGrams <= 500) {
        return 190
    } else if (weightGrams <= 2_000) {
        return 490
    } else if (weightGrams <= 10_000) {
        return 990
    }
}
