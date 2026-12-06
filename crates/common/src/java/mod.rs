pub mod download;

/// Versión mayor de Java que necesita una versión de Minecraft.
/// Soporta la numeración clásica (`1.x`) y la nueva (`26.x`+).
/// Si la versión no se puede interpretar se asume Java 21.
pub fn java_major_for(mc_version: &str) -> u8 {
    const DEFAULT: u8 = 21;
    let mut parts = mc_version.split('.');
    let Some(first) = parts.next().and_then(|p| p.parse::<u32>().ok()) else {
        return DEFAULT;
    };
    if first >= 26 {
        return 25;
    }
    if first != 1 {
        return DEFAULT;
    }
    let Some(minor) = parts.next().and_then(|p| p.parse::<u32>().ok()) else {
        return DEFAULT;
    };
    let patch = parts
        .next()
        .and_then(|p| p.parse::<u32>().ok())
        .unwrap_or(0);
    match minor {
        0..=16 => 8,
        17 => 16,
        18 | 19 => 17,
        20 if patch < 5 => 17,
        _ => 21,
    }
}

#[cfg(test)]
mod tests {
    use super::java_major_for;

    #[test]
    fn java_major_by_version() {
        for (version, java) in [
            ("1.12.2", 8),
            ("1.16.5", 8),
            ("1.17.1", 16),
            ("1.18.2", 17),
            ("1.19.4", 17),
            ("1.20", 17),
            ("1.20.4", 17),
            ("1.20.5", 21),
            ("1.21.1", 21),
            ("26.1", 25),
            ("26.1.2", 25),
            ("basura", 21),
            ("", 21),
        ] {
            assert_eq!(java_major_for(version), java, "{version}");
        }
    }
}
