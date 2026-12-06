//! Versiones de Forge y NeoForge: descarga y orden.

use serde_json::Value;
use std::cmp::Ordering;

const NEOFORGE_URL: &str =
    "https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/neoforge";
const FORGE_URL: &str =
    "https://files.minecraftforge.net/net/minecraftforge/forge/maven-metadata.json";

/// Prefijo de las builds de NeoForge para una versión de Minecraft
/// (`1.21.1` -> `21.1`, `1.21` -> `21.0`, `26.1.2` -> `26.1.2`).
pub fn mc_version_to_neoforge_prefix(mc_version: &str) -> String {
    let parts: Vec<&str> = mc_version.split('.').collect();
    let part = |i: usize| parts.get(i).copied().unwrap_or("0");
    if parts[0] == "1" {
        if parts.len() >= 3 {
            return format!("{}.{}", part(1), part(2));
        }
        return format!("{}.0", part(1));
    }
    if parts.len() >= 3 {
        return format!("{}.{}.{}", part(0), part(1), part(2));
    }
    format!("{}.{}.0", part(0), part(1))
}

/// Orden numérico por componentes (`21.1.9` < `21.1.10`). A igualdad numérica,
/// una versión final es más reciente que una con sufijo (`-beta`).
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    fn split(v: &str) -> (Vec<u64>, Option<&str>) {
        let (numbers, suffix) = match v.split_once('-') {
            Some((n, s)) => (n, Some(s)),
            None => (v, None),
        };
        (
            numbers.split('.').map(|p| p.parse().unwrap_or(0)).collect(),
            suffix,
        )
    }
    let (na, sa) = split(a);
    let (nb, sb) = split(b);
    na.cmp(&nb).then_with(|| match (sa, sb) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(x), Some(y)) => x.cmp(y),
    })
}

/// Ordena de la más antigua a la más reciente.
fn sort_oldest_first(versions: &mut [String]) {
    versions.sort_by(|a, b| compare_versions(a, b));
}

/// Las builds de Forge vienen como `<mc>-<forge>`; se ordena por la parte de Forge.
fn sort_forge_oldest_first(mc_version: &str, builds: &mut [Value]) {
    let forge_part = |v: &Value| {
        let full = v.as_str().unwrap_or("");
        full.strip_prefix(mc_version)
            .and_then(|r| r.strip_prefix('-'))
            .unwrap_or(full)
            .to_string()
    };
    builds.sort_by(|a, b| compare_versions(&forge_part(a), &forge_part(b)));
}

async fn get_json(client: &reqwest::Client, url: &str, what: &str) -> Result<Value, String> {
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Sin conexión: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("{what} respondió con error: {}", response.status()));
    }
    response
        .json()
        .await
        .map_err(|e| format!("JSON inválido: {e}"))
}

/// Versiones de NeoForge, de la más reciente a la más antigua.
pub async fn fetch_neoforge_versions(client: &reqwest::Client) -> Result<Vec<String>, String> {
    let data = get_json(client, NEOFORGE_URL, "NeoForge").await?;
    let mut versions: Vec<String> = data["versions"]
        .as_array()
        .ok_or("Formato inesperado en la respuesta de NeoForge")?
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    sort_oldest_first(&mut versions);
    versions.reverse();
    Ok(versions)
}

/// Mapa `versión de Minecraft -> builds de Forge`, cada lista de la más antigua a la más reciente.
pub async fn fetch_forge_versions(client: &reqwest::Client) -> Result<Value, String> {
    let mut data = get_json(client, FORGE_URL, "Forge").await?;
    if let Some(map) = data.as_object_mut() {
        for (mc_version, list) in map.iter_mut() {
            if let Some(builds) = list.as_array_mut() {
                sort_forge_oldest_first(mc_version, builds);
            }
        }
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neoforge_prefix() {
        assert_eq!(mc_version_to_neoforge_prefix("1.21.1"), "21.1");
        assert_eq!(mc_version_to_neoforge_prefix("1.21"), "21.0");
        assert_eq!(mc_version_to_neoforge_prefix("26.1.2"), "26.1.2");
        assert_eq!(mc_version_to_neoforge_prefix("26.1"), "26.1.0");
    }

    #[test]
    fn sorts_numerically_beta_below_final() {
        let mut v: Vec<String> = [
            "21.1.9",
            "21.1.10",
            "21.1.100",
            "20.4.237",
            "21.0.0-beta",
            "21.0.0",
            "26.1.2.73",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        sort_oldest_first(&mut v);
        assert_eq!(
            v,
            [
                "20.4.237",
                "21.0.0-beta",
                "21.0.0",
                "21.1.9",
                "21.1.10",
                "21.1.100",
                "26.1.2.73"
            ]
        );
    }

    #[test]
    fn sorts_forge_by_forge_part() {
        let mut b: Vec<Value> = ["1.20.1-47.3.10", "1.20.1-47.3.9", "1.20.1-47.10.0"]
            .iter()
            .map(|s| Value::String(s.to_string()))
            .collect();
        sort_forge_oldest_first("1.20.1", &mut b);
        let got: Vec<&str> = b.iter().filter_map(Value::as_str).collect();
        assert_eq!(got, ["1.20.1-47.3.9", "1.20.1-47.3.10", "1.20.1-47.10.0"]);
    }
}
