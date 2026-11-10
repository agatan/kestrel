// A property initializer cannot suspend.
package config

suspend fun fetchRemoteConfig(): Map<String, String> = emptyMap()

class AppConfig {
    val values: Map<String, String> = fetchRemoteConfig()
}
