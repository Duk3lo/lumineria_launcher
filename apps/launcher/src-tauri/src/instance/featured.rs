//! Pack destacado del catálogo oficial ("Jugar ahora").

use crate::error::LauncherError;
use crate::instance::profiles;
use lumineria_common::catalog::pick_featured;
use lumineria_common::studio::Studio;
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
    let Some((id, entry)) = pick_featured(catalog) else {
        return Value::Null;
    };
    let mut entry = entry.clone();
    // La marca viene de la red y acaba en la interfaz: solo pasan valores válidos.
    if let Some(fields) = entry.as_object_mut() {
        let brand = fields
            .remove("studio")
            .and_then(|s| serde_json::from_value::<Studio>(s).ok())
            .and_then(Studio::sanitized);
        if let Some(brand) = brand {
            fields.insert("studio".into(), json!(brand));
        }
    }
    json!({ "id": id, "entry": entry })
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

    #[test]
    fn la_marca_del_pack_llega_limpia_o_no_llega() {
        let entry = |studio| featured_json(&json!({ "p": { "featured": true, "studio": studio } }));
        let ok = entry(json!({ "name": "K", "accent": "red;}", "logo": "javascript:1" }));
        assert_eq!(ok["entry"]["studio"]["name"], "K");
        assert_eq!(ok["entry"]["studio"]["accent"], "");
        assert_eq!(ok["entry"]["studio"]["logo"], "");
        assert!(entry(json!({ "name": " " }))["entry"]
            .get("studio")
            .is_none());
        assert!(entry(json!("x"))["entry"].get("studio").is_none());
    }
}
