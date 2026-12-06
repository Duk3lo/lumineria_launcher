use crate::auth::models::AuthSession;
use crate::error::LauncherError;

#[tauri::command]
pub fn offline_login(username: String) -> Result<AuthSession, LauncherError> {
    let username = username.trim().to_string();
    if !is_valid_minecraft_username(&username) {
        return Err(LauncherError::Validation(
            "Nombre de usuario inválido".into(),
        ));
    }
    Ok(AuthSession {
        uuid: offline_uuid(&username),
        username,
        access_token: "0".to_string(),
        user_type: "legacy".to_string(),
        refresh_token: String::new(),
        expires_at: 0,
        owns_minecraft: false,
        auth_flow: "offline".to_string(),
    })
}

/// Nombre de Minecraft: 3-16 caracteres ASCII, letras, números o `_`.
pub fn is_valid_minecraft_username(username: &str) -> bool {
    let len = username.chars().count();
    (3..=16).contains(&len)
        && username
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn offline_uuid(username: &str) -> String {
    let mut bytes = md5::compute(format!("OfflinePlayer:{}", username)).0;
    bytes[6] = (bytes[6] & 0x0f) | 0x30;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = hex::encode(bytes);
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valida_nombre_y_uuid_estable() {
        assert!(offline_login("ab".into()).is_err());
        assert!(offline_login("nombre con espacio".into()).is_err());
        assert_eq!(offline_login("ab".into()).unwrap_err().kind(), "validation");
        let a = offline_login("  Steve_1 ".into()).unwrap();
        let b = offline_login("Steve_1".into()).unwrap();
        assert_eq!(a.username, "Steve_1");
        assert_eq!(a.uuid, b.uuid);
        assert_eq!(a.uuid.len(), 36);
    }
}
