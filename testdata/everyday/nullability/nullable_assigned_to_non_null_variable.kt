// A nullable value is assigned to a variable of a non-null type.
package environment

fun home(): String {
    var home = "/root"
    home = System.getProperty("user.home").takeIf { it.isNotEmpty() }
    return home
}
