// Valid look-alike: JDK classes of exported packages, including the supported sun.misc.Unsafe.
import java.util.concurrent.atomic.AtomicInteger
import javax.security.auth.x500.X500Principal
import sun.misc.Unsafe

val counter = AtomicInteger(0)

val unsafe: Unsafe? = null

fun subject(name: String): String = X500Principal(name).name
