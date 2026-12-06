//! Pack destacado del catálogo oficial ("Jugar ahora").

use crate::error::LauncherError;
use crate::instance::profiles;
use lumineria_common::catalog::pick_featured;
use serde_json::{json, Value};

/// Devuelve `{ id, entry }` del pack destacado o `null` si el catálogo no tiene.
/// Falla si no hay red, para que la interfaz ofrezca reintentar.
#[tauri::command]
pub async fn fetch_featured_pack(
    base_dir: String,
    force: Option<bool>,
) -> Result<Value, LauncherError> {
    let catalog = profiles::fetch_catalog(base_dir, force.unwrap_or(false)).await?;
    Ok(featured_json(&catalog))
}

fn featured_json(catalog: &Value) -> Value {
    pick_featured(catalog)
        .map(|(id, entry)| json!({ "id": id, "entry": entry }))
        .unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devuelve_id_y_entrada_o_null() {
        let cat = json!({
            "pack": { "title": "P", "featured": true, "server": { "address": "a.net", "port": 25565 } },
            "otro": { "title": "O" }
        });
        let out = featured_json(&cat);
        assert_eq!(out["id"], "pack");
        assert_eq!(out["entry"]["server"]["address"], "a.net");
        assert!(featured_json(&json!({ "otro": { "title": "O" } })).is_null());
    }
}
