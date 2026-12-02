// A Kotlin annotation class uses the Java meta-annotations instead of Kotlin's: allowed, kotlinc warns.
package audit

import java.lang.annotation.Retention
import java.lang.annotation.RetentionPolicy

@Retention(RetentionPolicy.RUNTIME)
annotation class Audited(val reason: String)

@Audited("billing")
class Invoice(val total: Long)
