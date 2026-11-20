// An enum entry's constructor argument and an `init` block read entries that are not created yet.
enum class Level(val weight: Int) {
    LOW(1),
    HIGH(LOW.weight + TOP.weight),
    TOP(10);

    val isHeaviest = this == TOP

    init {
        check(LOW.weight <= weight)
    }
}
