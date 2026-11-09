package headers.mixedjava

import headers.mixedjava.j.JavaBase
import headers.mixedjava.j.JavaUtil

class KotlinChild(name: String) : JavaBase(name) {
    override fun describe(): String = "kotlin " + name
    fun util() = JavaUtil.twice(3)
    val created = JavaUtil.create("x")
    val names = JavaUtil.names()
    fun counts() = JavaUtil.counts()
    val array = JavaUtil.array()
    val length = name.length
}
data class KotlinValue(val id: Int, val label: String)
fun useJava(base: JavaBase): String = base.describe()
interface KotlinService { fun serve(value: KotlinValue): String }
