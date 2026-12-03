import unittest
from orderdesk.api.routes import Routes
from orderdesk.services.orders import OrderService
from orderdesk.storage.orders import OrderRepository


class OrderTests(unittest.TestCase):
    def setUp(self):
        self.repository = OrderRepository(":memory:")
        self.addCleanup(self.repository.close)
        self.routes = Routes(OrderService(self.repository))

    def test_create_and_list(self):
        status, order = self.routes.dispatch(
            "POST",
            "/api/orders",
            {"customer": " Alice ", "lines": [{"sku": "pen", "quantity": 3}]},
        )
        self.assertEqual(status, 201)
        self.assertEqual(order["total_cents"], 450)
        self.assertEqual(order["customer"], "Alice")
        self.assertEqual(
            self.routes.dispatch("GET", "/api/orders")[1][0]["id"], order["id"]
        )

    def test_bad_request_does_not_write(self):
        for payload in [
            None,
            {},
            {"customer": "Alice", "lines": [{"sku": "pen", "quantity": -1}]},
        ]:
            self.assertEqual(
                self.routes.dispatch("POST", "/api/orders", payload)[0], 400
            )
        self.assertEqual(self.repository.list(), [])
