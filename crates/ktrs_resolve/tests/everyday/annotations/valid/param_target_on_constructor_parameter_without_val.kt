// Valid with warnings: `@param:` on constructor parameters without `val` (the target is redundant there), as injected configuration values are often written.
package config

@Target(AnnotationTarget.VALUE_PARAMETER, AnnotationTarget.FIELD)
annotation class Value(val expression: String)

class TrayRunner(
    @param:Value("#{properties.configDir}") configDir: String,
    @param:Value("\${logging.file.name}") logFileName: String,
    @param:Value("#{properties.port}") val port: Int,
) {
    val configFile = "$configDir/application.yml"
    val logFile = logFileName.ifEmpty { "app.log" }
}
