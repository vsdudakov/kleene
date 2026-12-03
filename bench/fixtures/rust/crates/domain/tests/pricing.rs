use orderdesk_domain::{orders::Line, pricing::total_cents};
#[test]
fn quantities_and_products() {
    let lines = vec![Line { sku: "notebook".into(), quantity: 3 }, Line { sku: "pen".into(), quantity: 2 }];
    assert_eq!(total_cents(&lines), Ok(2400));
}
#[test]
fn rejects_invalid_lines() {
    assert!(total_cents(&[]).is_err());
    for (sku, quantity) in [("pen", 0), ("missing", 1)] {
        assert!(total_cents(&[Line { sku: sku.into(), quantity }]).is_err());
    }
}
