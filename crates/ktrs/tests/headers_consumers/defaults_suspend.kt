package headers.consumer

import headers.defaultssuspend.Defaults
import headers.defaultssuspend.defaultCall
import headers.defaultssuspend.suspendTop
import headers.defaultssuspend.varargCall

fun consumeDefaults(): String = Defaults().call() + defaultCall() + varargCall("x", 1L, 2L)
suspend fun consumeSuspend(): String {
    val number: Int = Defaults().suspendCall("x")
    val text: String = suspendTop()
    return text + number
}
