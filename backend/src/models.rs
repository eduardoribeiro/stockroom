use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::FromRow;
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, FromRow, ToSchema)]
pub struct Material {
    pub id: String,
    pub tech_type: String,
    pub material_class: String,
    pub brand: String,
    pub name: String,
    #[sqlx(json)] #[schema(value_type = Object)]
    pub specs: Value,
    pub registry_id: Option<String>,
    #[sqlx(json(nullable))] #[schema(value_type = Option<Object>)]
    pub provenance: Option<Value>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewMaterial {
    #[serde(default = "fdm")] pub tech_type: String,
    pub material_class: String,
    #[serde(default)] pub brand: String,
    pub name: String,
    #[serde(default = "empty_obj")] #[schema(value_type = Object)]
    pub specs: Value,
    pub registry_id: Option<String>,
    #[schema(value_type = Option<Object>)]
    pub provenance: Option<Value>,
}

#[derive(Debug, Clone, Serialize, FromRow, ToSchema)]
pub struct StockItem {
    pub id: String,
    pub material_id: String,
    pub tech_type: String,
    #[sqlx(json)] #[schema(value_type = Object)]
    pub variant: Value,
    pub unit: String,
    pub initial_qty: f64,
    pub remaining_qty: f64,
    pub location: Option<String>,
    pub status: String,
    pub lot: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewStockItem {
    pub material_id: String,
    #[serde(default = "empty_obj")] #[schema(value_type = Object)]
    pub variant: Value,
    #[serde(default = "grams")] pub unit: String,
    pub initial_qty: f64,
    pub remaining_qty: Option<f64>,
    pub location: Option<String>,
    pub lot: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateStockItem {
    pub remaining_qty: Option<f64>,
    pub location: Option<String>,
    pub status: Option<String>,
}

#[derive(Debug, Clone, Serialize, FromRow, ToSchema)]
pub struct Machine {
    pub id: String,
    pub tech_type: String,
    pub name: String,
    pub adapter_kind: String,
    #[sqlx(json)] #[schema(value_type = Object)]
    pub connection: Value,
    #[sqlx(json)] #[schema(value_type = Object)]
    pub capabilities: Value,
    pub registry_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewMachine {
    #[serde(default = "fdm")] pub tech_type: String,
    pub name: String,
    pub adapter_kind: String,
    #[serde(default = "empty_obj")] #[schema(value_type = Object)]
    pub connection: Value,
    #[serde(default = "empty_obj")] #[schema(value_type = Object)]
    pub capabilities: Value,
    pub registry_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, FromRow, ToSchema)]
pub struct MaterialBay {
    pub id: String,
    pub machine_id: String,
    pub unit_index: i64,
    pub slot_index: i64,
    pub stock_item_id: Option<String>,
    pub state: String,
    #[sqlx(json)] #[schema(value_type = Object)]
    pub material_snapshot: Value,
    pub updated_at: String,
}

/// The spool currently assigned to a bay, with what is left of it.
#[derive(Debug, Clone, Serialize, FromRow, ToSchema)]
pub struct AssignedStock {
    pub stock_item_id: String,
    pub material_id: String,
    pub material_name: String,
    pub material_class: String,
    pub color_hex: Option<String>,
    pub remaining_qty: f64,
    pub initial_qty: f64,
    pub unit: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct BayView {
    #[serde(flatten)]
    pub bay: MaterialBay,
    pub assigned: Option<AssignedStock>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct AssignBay {
    /// `null` unloads the slot.
    pub stock_item_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, FromRow, ToSchema)]
pub struct Job {
    pub id: String,
    pub machine_id: String,
    pub tech_type: String,
    pub name: String,
    pub state: String,
    pub progress: f64,
    #[sqlx(json)] #[schema(value_type = Vec<crate::domain::PlannedMaterial>)]
    pub planned_materials: Value,
    #[sqlx(json)] #[schema(value_type = Vec<Object>)]
    pub consumed: Value,
    pub started_at: Option<String>,
    pub ended_at: Option<String>,
    pub created_at: String,
    /// Filament that was extruded but could not be booked to a spool.
    pub unbooked_mm: f64,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewJob {
    pub machine_id: String,
    pub name: String,
    #[serde(default)] pub planned_materials: Vec<crate::domain::PlannedMaterial>,
}

#[derive(Debug, Clone, Serialize, FromRow, ToSchema)]
pub struct Profile {
    pub id: String,
    pub tech_type: String,
    pub name: String,
    pub material_id: String,
    pub machine_id: Option<String>,
    #[sqlx(json(nullable))] #[schema(value_type = Option<Object>)]
    pub machine_match: Option<Value>,
    #[sqlx(json)] #[schema(value_type = Object)]
    pub environment: Value,
    #[sqlx(json)] #[schema(value_type = Object)]
    pub settings: Value,
    pub source: String,
    pub registry_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewProfile {
    #[serde(default = "fdm")] pub tech_type: String,
    pub name: String,
    pub material_id: String,
    /// Exactly one of `machine_id` / `machine_match` must be set.
    pub machine_id: Option<String>,
    #[schema(value_type = Option<Object>)]
    pub machine_match: Option<Value>,
    #[serde(default = "empty_obj")] #[schema(value_type = Object)]
    pub environment: Value,
    #[schema(value_type = Object)]
    pub settings: Value,
}

#[derive(Debug, Clone, Serialize, FromRow, ToSchema)]
pub struct ApiToken {
    pub id: String,
    pub name: String,
    pub prefix: String,
    #[sqlx(json)] #[schema(value_type = Vec<String>)]
    pub scopes: Value,
    pub created_at: String,
    pub last_used_at: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewToken { pub name: String }

#[derive(Debug, Serialize, ToSchema)]
pub struct CreatedToken {
    #[serde(flatten)] pub token: ApiToken,
    /// Shown once; only a hash is stored.
    pub secret: String,
}

fn fdm() -> String { "fdm".into() }
fn grams() -> String { "g".into() }
fn empty_obj() -> Value { Value::Object(Default::default()) }
