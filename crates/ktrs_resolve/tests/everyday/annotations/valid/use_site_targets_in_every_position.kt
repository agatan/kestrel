// Every use-site target where it belongs; none of them is an error.
@file:JvmName("UseSites")
@file:Marker

package everyday.annotations

@Target(
    AnnotationTarget.FILE, AnnotationTarget.FIELD, AnnotationTarget.PROPERTY, AnnotationTarget.PROPERTY_GETTER,
    AnnotationTarget.PROPERTY_SETTER, AnnotationTarget.VALUE_PARAMETER, AnnotationTarget.FUNCTION,
)
@Repeatable
annotation class Marker

class Settings(
    @param:Marker @property:Marker @field:Marker @get:Marker val name: String,
    @set:Marker @setparam:Marker var retries: Int,
) {
    @field:Marker
    @get:Marker
    val path: String = "/tmp/$name"

    @delegate:Marker
    val size: Int by lazy { path.length }

    @property:Marker
    @set:Marker
    @setparam:Marker
    var enabled: Boolean = true

    @all:Marker
    var verbose: Boolean = false
}

fun @receiver:Marker Settings.describe(): String = "$name $path $size $retries $enabled $verbose"

val @receiver:Marker Settings.summary: String get() = describe()
