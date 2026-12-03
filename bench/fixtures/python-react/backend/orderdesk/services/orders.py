from dataclasses import asdict
from orderdesk.domain.models import OrderLine, Product
from orderdesk.domain.pricing import total_cents
from orderdesk.storage.orders import OrderRepository

CATALOG = {
    p.sku: p for p in [Product("notebook", "Notebook", 700), Product("pen", "Pen", 150)]
}


class OrderService:
    def __init__(self, repository: OrderRepository):
        self.repository = repository

    def catalog(self):
        return [asdict(product) for product in CATALOG.values()]

    def create(self, payload: dict):
        customer = payload.get("customer", "")
        if not isinstance(customer, str) or not customer.strip():
            raise ValueError("Customer is required")
        raw_lines = payload.get("lines", [])
        if not isinstance(raw_lines, list) or any(
            not isinstance(line, dict) for line in raw_lines
        ):
            raise ValueError("Invalid order lines")
        lines = [
            OrderLine(line.get("sku", ""), line.get("quantity", 0))
            for line in raw_lines
        ]
        return self.repository.create(
            customer.strip(), total_cents(CATALOG, lines), lines
        )

    def list(self):
        return self.repository.list()
