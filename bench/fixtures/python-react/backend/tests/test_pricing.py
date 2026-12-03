import unittest
from orderdesk.domain.models import OrderLine
from orderdesk.domain.pricing import total_cents
from orderdesk.services.orders import CATALOG


class PricingTests(unittest.TestCase):
    def test_multiple_quantities(self):
        self.assertEqual(
            total_cents(CATALOG, [OrderLine("notebook", 3), OrderLine("pen", 2)]), 2400
        )

    def test_invalid_lines(self):
        for lines in [
            [],
            [OrderLine("missing", 1)],
            [OrderLine("pen", 0)],
            [OrderLine("pen", True)],
            [OrderLine("pen", 1.5)],
        ]:
            with self.subTest(lines=lines), self.assertRaises(ValueError):
                total_cents(CATALOG, lines)
