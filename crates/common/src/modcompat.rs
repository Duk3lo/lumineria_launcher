//! ¿Sirve este JAR para el cargador y la versión de Minecraft de un pack?

use crate::moddeps::read_text;
use std::cmp::Ordering;
use std::io::Cursor;

/// `1.21.1` → `[1, 21, 1]`. `None` si no son números separados por puntos.
fn version(text: &str) -> Option<Vec<u32>> {
    let text = text.split(['-', '+']).next()?;
    text.split('.').map(|n| n.parse().ok()).collect()
}

fn compare(a: &[u32], b: &[u32]) -> Ordering {
    let at = |v: &[u32], i: usize| v.get(i).copied().unwrap_or(0);
    (0..a.len().max(b.len()))
        .map(|i| at(a, i).cmp(&at(b, i)))
        .find(|o| o.is_ne())
        .unwrap_or(Ordering::Equal)
}

/// Predicado de Fabric (`>=1.21 <1.22`, `~1.21.1`, `1.21.x`, `*`). `None` si no se entiende.
fn fabric_accepts(predicate: &str, mc: &[u32]) -> Option<bool> {
    let mut accepted = true;
    for term in predicate.split_whitespace() {
        if term == "*" {
            continue;
        }
        let digits = term.find(|c: char| c.is_ascii_digit())?;
        let (operator, rest) = term.split_at(digits);
        let wildcard = rest.trim_end_matches(['x', 'X', '*']);
        if wildcard.len() != rest.len() {
            let prefix = version(wildcard.trim_end_matches('.'))?;
            accepted &= mc.starts_with(&prefix);
            continue;
        }
        let wanted = version(rest)?;
        let order = compare(mc, &wanted);
        // `~1.21.1` fija la menor y `^1.21.1`, la mayor.
        let same = |parts: usize| (0..parts).all(|i| mc.get(i) == wanted.get(i));
        accepted &= match operator {
            "" | "=" => order.is_eq(),
            ">=" => order.is_ge(),
            ">" => order.is_gt(),
            "<=" => order.is_le(),
            "<" => order.is_lt(),
            "~" => order.is_ge() && same(2),
            "^" => order.is_ge() && same(1),
            _ => return None,
        };
    }
    Some(accepted)
}

/// Rango de Maven (`[1.21.1,1.22)`, `[1.21.1]`). Una versión suelta es solo un mínimo.
fn maven_accepts(range: &str, mc: &[u32]) -> Option<bool> {
    let range = range.trim();
    if range.is_empty() || range == "*" {
        return Some(true);
    }
    if !range.starts_with(['[', '(']) {
        return Some(compare(mc, &version(range)?).is_ge());
    }
    let mut rest = range;
    while let Some(start) = rest.find(['[', '(']) {
        let end = start + rest[start..].find([']', ')'])?;
        let (low_open, high_open) = (&rest[start..=start] == "(", &rest[end..=end] == ")");
        let body = &rest[start + 1..end];
        let (low, high) = body.split_once(',').unwrap_or((body, body));
        let above = low.trim().is_empty() || {
            let order = compare(mc, &version(low.trim())?);
            order.is_gt() || (order.is_eq() && !low_open)
        };
        let below = high.trim().is_empty() || {
            let order = compare(mc, &version(high.trim())?);
            order.is_lt() || (order.is_eq() && !high_open)
        };
        if above && below {
            return Some(true);
        }
        rest = &rest[end + 1..];
    }
    Some(false)
}

fn fabric_minecraft(text: &str, mc: &[u32]) -> Option<bool> {
    let json: serde_json::Value = serde_json::from_str(text).ok()?;
    match &json["depends"]["minecraft"] {
        serde_json::Value::String(one) => fabric_accepts(one, mc),
        serde_json::Value::Array(any) => {
            let results: Vec<_> = any
                .iter()
                .map(|p| p.as_str().and_then(|p| fabric_accepts(p, mc)))
                .collect();
            if results.contains(&Some(true)) {
                return Some(true);
            }
            (!results.contains(&None)).then_some(false)
        }
        _ => None,
    }
}

fn forge_minecraft(text: &str, mc: &[u32]) -> Option<bool> {
    let doc: toml::Table = text.parse().ok()?;
    let range = doc
        .get("dependencies")?
        .as_table()?
        .values()
        .filter_map(|v| v.as_array())
        .flatten()
        .find(|dep| dep.get("modId").and_then(|m| m.as_str()) == Some("minecraft"))?
        .get("versionRange")?
        .as_str()?;
    maven_accepts(range, mc)
}

/// `false` si el JAR no trae el descriptor de `loader` o declara otra versión de
/// Minecraft. Sin versión declarada, o si no se entiende, solo decide el cargador.
pub fn jar_supports(jar: &[u8], loader: &str, minecraft: &str) -> bool {
    let Ok(mut archive) = zip::ZipArchive::new(Cursor::new(jar)) else {
        return false;
    };
    let names: &[&str] = match loader.to_ascii_lowercase().as_str() {
        "fabric" => &["fabric.mod.json"],
        "forge" => &["META-INF/mods.toml"],
        "neoforge" => &["META-INF/neoforge.mods.toml", "META-INF/mods.toml"],
        _ => return false,
    };
    let Some((name, text)) = names
        .iter()
        .find_map(|name| Some((name, read_text(&mut archive, name)?)))
    else {
        return false;
    };
    let Some(mc) = version(minecraft) else {
        return true;
    };
    let accepted = if *name == "fabric.mod.json" {
        fabric_minecraft(&text, &mc)
    } else {
        forge_minecraft(&text, &mc)
    };
    accepted.unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn jar(name: &str, text: &str) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(text.as_bytes()).unwrap();
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn entiende_los_predicados_de_fabric() {
        let mc = [1, 21, 1];
        for si in [
            "*",
            "1.21.1",
            "~1.21",
            "~1.21.1",
            ">=1.21 <1.22",
            "1.21.x",
            ">=1.21-",
        ] {
            assert_eq!(fabric_accepts(si, &mc), Some(true), "{si}");
        }
        for no in ["1.21", "~1.20.1", "<1.21", "1.20.x", ">=1.21.2"] {
            assert_eq!(fabric_accepts(no, &mc), Some(false), "{no}");
        }
        assert_eq!(fabric_accepts("${mc}", &mc), None);
    }

    #[test]
    fn entiende_los_rangos_de_maven() {
        let mc = [1, 21, 1];
        for si in [
            "[1.21.1]",
            "[1.21,1.22)",
            "[1.21.1,)",
            "1.21",
            "[1.20.1],[1.21.1]",
        ] {
            assert_eq!(maven_accepts(si, &mc), Some(true), "{si}");
        }
        for no in ["[1.21]", "(1.21.1,1.22)", "[1.20,1.21.1)", "(,1.21)"] {
            assert_eq!(maven_accepts(no, &mc), Some(false), "{no}");
        }
    }

    #[test]
    fn descarta_otro_cargador_u_otra_version() {
        let fabric = jar(
            "fabric.mod.json",
            r#"{"id":"m","depends":{"minecraft":["1.20.1","~1.21.1"]}}"#,
        );
        assert!(jar_supports(&fabric, "fabric", "1.21.1"));
        assert!(!jar_supports(&fabric, "fabric", "1.19.2"));
        assert!(!jar_supports(&fabric, "neoforge", "1.21.1"));
        assert!(!jar_supports(&fabric, "paper", "1.21.1"));
        assert!(jar_supports(
            &jar("fabric.mod.json", "{}"),
            "fabric",
            "1.21.1"
        ));
        let neo = jar(
            "META-INF/neoforge.mods.toml",
            "[[dependencies.m]]\nmodId=\"minecraft\"\nversionRange=\"[1.21.1,1.22)\"\n",
        );
        assert!(jar_supports(&neo, "NeoForge", "1.21.1"));
        assert!(!jar_supports(&neo, "NeoForge", "1.20.4"));
        assert!(!jar_supports(b"no es un zip", "fabric", "1.21.1"));
    }
}
