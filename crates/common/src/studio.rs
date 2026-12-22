//! Marca de un estudio (`studio.json`, junto a `modpacks.json`).

use serde::{Deserialize, Serialize};

const MAX_NAME: usize = 40;
const MAX_TAGLINE: usize = 90;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Studio {
    pub name: String,
    #[serde(default)]
    pub tagline: String,
    /// Color `#rrggbb`; vacío = el del launcher.
    #[serde(default)]
    pub accent: String,
    /// Color de fondo `#rrggbb`; vacío = el del launcher.
    #[serde(default)]
    pub background: String,
    /// URL de la imagen de portada del inicio; vacía = sin portada.
    #[serde(default)]
    pub cover: String,
    /// URL del logo; vacía = sin logo.
    #[serde(default)]
    pub logo: String,
}

fn clean(text: &str, max: usize) -> String {
    let visible: String = text.chars().filter(|c| !c.is_control()).collect();
    visible.trim().chars().take(max).collect()
}

fn is_hex_color(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit())
}

impl Studio {
    /// Recorta y descarta lo que no sea válido. `None` si no queda nombre.
    /// El logo solo se acepta por HTTPS (o HTTP en `localhost`, para pruebas).
    pub fn sanitized(self) -> Option<Self> {
        let name = clean(&self.name, MAX_NAME);
        if name.is_empty() {
            return None;
        }
        let url = |u: String| {
            let ok = u.starts_with("https://") || u.starts_with("http://localhost");
            if ok {
                u
            } else {
                String::new()
            }
        };
        let color = |c: String| if is_hex_color(&c) { c } else { String::new() };
        Some(Self {
            name,
            tagline: clean(&self.tagline, MAX_TAGLINE),
            accent: color(self.accent),
            background: color(self.background),
            cover: url(self.cover),
            logo: url(self.logo),
        })
    }
}

/// Convierte el código que escribe el jugador (`usuario/repositorio` de GitHub Pages
/// o una URL `https://`) en la URL base donde publica el estudio.
pub fn base_url_from_code(code: &str) -> Option<String> {
    let code = code.trim().trim_end_matches('/');
    let code = code
        .strip_suffix("/modpacks.json")
        .or_else(|| code.strip_suffix("/studio.json"))
        .unwrap_or(code);
    if code.is_empty()
        || code
            .chars()
            .any(|c| c.is_whitespace() || "?#@\\".contains(c))
    {
        return None;
    }
    if let Some(rest) = code.strip_prefix("https://") {
        return (!rest.is_empty()).then(|| code.to_string());
    }
    let (user, repo) = code.split_once('/')?;
    let ok = |s: &str| {
        !s.is_empty()
            && s != ".."
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    (ok(user) && ok(repo))
        .then(|| format!("https://{}.github.io/{repo}", user.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limpia_los_datos_no_validos() {
        let s = Studio {
            name: "  Kondra\n ".into(),
            tagline: "x".repeat(200),
            accent: "red;}".into(),
            logo: "javascript:alert(1)".into(),
            ..Studio::default()
        }
        .sanitized()
        .unwrap();
        assert_eq!(s.name, "Kondra");
        assert_eq!(s.tagline.len(), MAX_TAGLINE);
        assert!(s.accent.is_empty() && s.logo.is_empty());
        assert!(Studio::default().sanitized().is_none());
    }

    #[test]
    fn interpreta_el_codigo_del_estudio() {
        assert_eq!(
            base_url_from_code("Duk3lo/packs").as_deref(),
            Some("https://duk3lo.github.io/packs")
        );
        assert_eq!(
            base_url_from_code("https://a.net/x/modpacks.json").as_deref(),
            Some("https://a.net/x")
        );
        for malo in [
            "",
            "http://a.net",
            "solo",
            "a/../b",
            "https://u@a.net",
            "a b/c",
        ] {
            assert!(base_url_from_code(malo).is_none(), "{malo}");
        }
    }
}
