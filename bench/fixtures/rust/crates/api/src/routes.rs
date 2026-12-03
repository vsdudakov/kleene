use crate::service::Service;
use serde_json::{json, Value};
pub fn dispatch(service: &mut Service, method: &str, path: &str, body: &str) -> (u16, Value) {
    match (method, path) {
        ("GET", "/api/health") => (200, json!({"status": "ok"})),
        ("GET", "/api/orders") => match service.repository.list() {
            Ok(orders) => (200, json!(orders)),
            Err(_) => (500, json!({"error": "Storage unavailable"})),
        },
        ("POST", "/api/orders") => match serde_json::from_str(body) {
            Ok(input) => match service.create(input) {
                Ok(order) => (201, json!(order)),
                Err(_) => (400, json!({"error": "Invalid order"})),
            },
            Err(_) => (400, json!({"error": "Invalid JSON"})),
        },
        _ => (404, json!({"error": "Not found"})),
    }
}
