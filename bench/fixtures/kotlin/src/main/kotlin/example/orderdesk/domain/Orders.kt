package example.orderdesk.domain

data class Line(val sku: String, val quantity: Long)
data class NewOrder(val customer: String, val lines: List<Line>)
data class Order(val id: Long, val customer: String, val total_cents: Long)
