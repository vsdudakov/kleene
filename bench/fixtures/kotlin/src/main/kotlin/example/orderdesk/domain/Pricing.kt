package example.orderdesk.domain

object Pricing {
    private val prices = mapOf("notebook" to 700L, "pen" to 150L)
    fun totalCents(lines: List<Line>): Long {
        require(lines.isNotEmpty()) { "Order needs items" }
        return lines.fold(0L) { total, line ->
            require(line.quantity > 0) { "Invalid quantity" }
            val price = requireNotNull(prices[line.sku]) { "Unknown product" }
            Math.addExact(total, Math.multiplyExact(price, line.quantity))
        }
    }
}
