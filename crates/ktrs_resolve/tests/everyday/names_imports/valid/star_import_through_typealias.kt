// Valid: a star import of a type alias of an enum imports the enum's entries.
package app

import app.Level.*
import app.Targets.*

enum class Severity { LOW, HIGH }

typealias Level = Severity
typealias Targets = AnnotationTarget

@Target(CLASS, FUNCTION)
annotation class Audited

@Audited
fun classify(score: Int): Severity = if (score > 10) HIGH else LOW
