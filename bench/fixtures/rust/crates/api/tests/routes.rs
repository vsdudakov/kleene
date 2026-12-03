use orderdesk_api::{routes::dispatch, service::Service};
use orderdesk_storage::Orders;
#[test]
fn creates_and_lists_orders_through_routes() {
    let mut service = Service { repository: Orders::open(":memory:").unwrap() };
    let (status, order) =
        dispatch(&mut service, "POST", "/api/orders", r#"{"customer":" Alice ","lines":[{"sku":"pen","quantity":3}]}"#);
    assert_eq!(status, 201);
    assert_eq!(order["total_cents"], 450);
    assert_eq!(order["customer"], "Alice");
    let (status, orders) = dispatch(&mut service, "GET", "/api/orders", "");
    assert_eq!(status, 200);
    assert_eq!(orders.as_array().unwrap().len(), 1);
}
#[test]
fn invalid_orders_do_not_write() {
    let mut service = Service { repository: Orders::open(":memory:").unwrap() };
    for body in
        ["invalid", r#"{"customer":"","lines":[]}"#, r#"{"customer":"Alice","lines":[{"sku":"pen","quantity":0}]}"#]
    {
        assert_eq!(dispatch(&mut service, "POST", "/api/orders", body).0, 400);
    }
    assert!(service.repository.list().unwrap().is_empty());
}
