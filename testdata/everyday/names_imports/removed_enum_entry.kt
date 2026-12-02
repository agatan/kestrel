// The enum entry `CANCELLED` was removed; a use remains.
package tickets

enum class Status { OPEN, IN_PROGRESS, DONE }

class Ticket(val id: Int, var status: Status)

fun cancel(ticket: Ticket) {
    ticket.status = Status.CANCELLED
}
