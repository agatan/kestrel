// A nullable limit is compared without a default.
package quotas

class Plan(val name: String, val maxProjects: Int?)

fun canCreateProject(plan: Plan, existing: Int): Boolean = plan.maxProjects > existing
