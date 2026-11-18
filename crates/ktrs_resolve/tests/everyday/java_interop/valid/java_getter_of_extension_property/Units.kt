// Valid: a Java class implements Kotlin extension properties with getters taking the receiver.
interface Units {
    val Int.px: String
    val <T> T.label: String
}

class Screen : JavaUnits()

fun describe(screen: Screen): String = with(screen) { 12.px + " " + 3.5.label }
