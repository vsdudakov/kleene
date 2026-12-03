use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Line {
    pub sku: String,
    pub quantity: u32,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct NewOrder {
    pub customer: String,
    pub lines: Vec<Line>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Order {
    pub id: u64,
    pub customer: String,
    pub total_cents: u64,
}
