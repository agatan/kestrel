// Mistake: a suspend function is called in the default value of a parameter, and coroutineContext is taken by reference.
import kotlin.coroutines.coroutineContext

suspend fun currentTenant(): String = "main"

suspend fun loadOrders(tenant: String = currentTenant()): List<String> = listOf(tenant)

val contextReader = ::coroutineContext
