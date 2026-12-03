use orderdesk_domain::{
    orders::{NewOrder, Order},
    pricing::total_cents,
};
use orderdesk_storage::Orders;
pub struct Service {
    pub repository: Orders,
}
impl Service {
    pub fn create(&mut self, input: NewOrder) -> Result<Order, String> {
        let customer = input.customer.trim();
        if customer.is_empty() {
            return Err("Customer is required".into());
        }
        let total = total_cents(&input.lines)?;
        self.repository.create(customer, total).map_err(|e| e.to_string())
    }
}
