// Valid: components of Java records that implement a generic interface are read as properties.
package app

import legacy.model.Customer
import legacy.model.Entry

fun label(customer: Customer): String = "${customer.id}: ${customer.name}"

fun total(entries: List<Entry<String>>): Int = entries.filter { it.id.isNotEmpty() }.sumOf { it.count }
