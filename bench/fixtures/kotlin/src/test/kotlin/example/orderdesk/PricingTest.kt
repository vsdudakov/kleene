package example.orderdesk
import example.orderdesk.domain.*
import kotlin.test.*
class PricingTest {
    @Test fun quantities() { assertEquals(2400L, Pricing.totalCents(listOf(Line("notebook", 3), Line("pen", 2)))) }
    @Test fun invalidLines() {
        assertFailsWith<IllegalArgumentException> { Pricing.totalCents(emptyList()) }
        assertFailsWith<IllegalArgumentException> { Pricing.totalCents(listOf(Line("pen", 0))) }
        assertFailsWith<ArithmeticException> { Pricing.totalCents(listOf(Line("pen", Long.MAX_VALUE))) }
    }
}
