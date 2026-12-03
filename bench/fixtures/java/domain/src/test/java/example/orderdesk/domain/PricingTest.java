package example.orderdesk.domain;
import org.junit.jupiter.api.Test;
import java.util.List;
import static org.junit.jupiter.api.Assertions.*;
class PricingTest {
    @Test void quantities() { assertEquals(2400, Pricing.totalCents(List.of(new Line("notebook", 3), new Line("pen", 2)))); }
    @Test void invalidLines() {
        assertThrows(IllegalArgumentException.class, () -> Pricing.totalCents(List.of()));
        assertThrows(IllegalArgumentException.class, () -> Pricing.totalCents(List.of(new Line("pen", 0))));
        assertThrows(ArithmeticException.class, () -> Pricing.totalCents(List.of(new Line("pen", Long.MAX_VALUE))));
    }
}
