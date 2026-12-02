// Valid look-alike: the default value is a suspend lambda that calls the suspend function later, or a plain call.
suspend fun currentTenant(): String = "main"

fun defaultTenant(): String = "main"

suspend fun loadOrders(tenant: String = defaultTenant(), resolve: suspend () -> String = { currentTenant() }): List<String> =
    listOf(tenant, resolve())

val tenantReader = ::currentTenant
