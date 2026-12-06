//! Última conexión recordada. El token de una conexión remota va al llavero del
//! sistema; el JSON solo guarda la URL sin él.

use crate::error::ManagerError;
use serde::{Deserialize, Serialize};
use std::path::Path;

const KEYRING_SERVICE: &str = "Lumineria Manager";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    mode: String,
    folder: Option<String>,
    url: Option<String>,
    /// La conexión usaba un token, que se busca en el llavero.
    #[serde(default)]
    has_token: bool,
}

/// Aviso que la interfaz debe mostrar al restaurar la conexión.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenNotice {
    /// No se pudo recuperar el token: el usuario tiene que pegarlo otra vez.
    PasteToken,
    /// Sin llavero para migrar: el archivo antiguo conserva el token.
    LegacyPlaintext,
}

#[derive(Debug, Serialize)]
pub struct RestoredConnection {
    mode: String,
    folder: Option<String>,
    /// Lista para conectar, salvo con `TokenNotice::PasteToken`.
    url: Option<String>,
    notice: Option<TokenNotice>,
}

/// Sin detalle a propósito: algunos errores del llavero contienen el secreto.
#[derive(Debug)]
pub struct KeyringUnavailable;

/// Almacén de secretos. La cuenta es la URL sin token, así un token nunca se
/// envía a un destino distinto del suyo.
pub trait TokenStore {
    fn get(&self, account: &str) -> Result<Option<String>, KeyringUnavailable>;
    fn set(&self, account: &str, token: &str) -> Result<(), KeyringUnavailable>;
    fn delete(&self, account: &str) -> Result<(), KeyringUnavailable>;
}

pub struct SystemKeyring;

fn entry(account: &str) -> Result<keyring::Entry, KeyringUnavailable> {
    keyring::Entry::new(KEYRING_SERVICE, account).map_err(|_| KeyringUnavailable)
}

impl TokenStore for SystemKeyring {
    fn get(&self, account: &str) -> Result<Option<String>, KeyringUnavailable> {
        match entry(account)?.get_password() {
            Ok(token) => Ok(Some(token)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(KeyringUnavailable),
        }
    }

    fn set(&self, account: &str, token: &str) -> Result<(), KeyringUnavailable> {
        entry(account)?
            .set_password(token)
            .map_err(|_| KeyringUnavailable)
    }

    fn delete(&self, account: &str) -> Result<(), KeyringUnavailable> {
        match entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(KeyringUnavailable),
        }
    }
}

/// Separa el parámetro `token` del resto de la URL, que queda tal cual.
fn split_token(url: &str) -> (String, Option<String>) {
    let (url, fragment) = match url.find('#') {
        Some(i) => url.split_at(i),
        None => (url, ""),
    };
    let Some((base, query)) = url.split_once('?') else {
        return (format!("{url}{fragment}"), None);
    };

    let mut token = None;
    let mut rest = Vec::new();
    for pair in query.split('&') {
        match pair.split_once('=').unwrap_or((pair, "")) {
            ("token", value) => token = Some(value.to_string()).filter(|v| !v.is_empty()),
            _ => rest.push(pair),
        }
    }

    let mut clean = base.to_string();
    if !rest.is_empty() {
        clean.push('?');
        clean.push_str(&rest.join("&"));
    }
    clean.push_str(fragment);
    (clean, token)
}

/// Inverso de `split_token`.
fn join_token(url: &str, token: &str) -> String {
    let (url, fragment) = match url.find('#') {
        Some(i) => url.split_at(i),
        None => (url, ""),
    };
    let separator = if url.contains('?') { '&' } else { '?' };
    format!("{url}{separator}token={token}{fragment}")
}

fn read_record(path: &Path) -> Result<Option<Record>, ManagerError> {
    if !path.exists() {
        return Ok(None);
    }
    let data = std::fs::read_to_string(path)?;
    Ok(Some(serde_json::from_str(&data)?))
}

fn write_record(path: &Path, record: &Record) -> Result<(), ManagerError> {
    let json = serde_json::to_string_pretty(record)?;
    Ok(std::fs::write(path, json)?)
}

fn forget_token(tokens: &dyn TokenStore, account: &str) {
    if tokens.delete(account).is_err() {
        eprintln!("[Conexión] no pude borrar un token antiguo del llavero");
    }
}

/// Guarda la conexión. Devuelve `false` si tenía token y no se pudo recordar.
pub fn save(
    path: &Path,
    tokens: &dyn TokenStore,
    mode: String,
    folder: Option<String>,
    url: Option<String>,
) -> Result<bool, ManagerError> {
    // Un archivo anterior ilegible se sobrescribe igualmente.
    let previous = read_record(path).ok().flatten();
    let (url, token) = match url.as_deref().map(split_token) {
        Some((clean, token)) => (Some(clean), token),
        None => (None, None),
    };

    let mut remembered = true;
    if let (Some(account), Some(token)) = (&url, &token) {
        if tokens.set(account, token).is_err() {
            remembered = false;
            // Que no quede uno anterior que ya no corresponda.
            forget_token(tokens, account);
        }
    }

    let record = Record {
        mode,
        folder,
        url,
        has_token: token.is_some(),
    };
    write_record(path, &record)?;

    if let Some(old) = previous.filter(|old| old.has_token) {
        if let Some(account) = old.url {
            if !record.has_token || record.url.as_ref() != Some(&account) {
                forget_token(tokens, &account);
            }
        }
    }
    Ok(remembered)
}

/// Lee la última conexión y migra los archivos antiguos con el token en la URL.
/// Si el llavero falla durante la migración, el archivo no se toca.
pub fn load(
    path: &Path,
    tokens: &dyn TokenStore,
) -> Result<Option<RestoredConnection>, ManagerError> {
    let Some(mut record) = read_record(path)? else {
        return Ok(None);
    };
    let mut url = record.url.clone();
    let mut notice = None;

    if let Some(stored) = &record.url {
        let (clean, legacy_token) = split_token(stored);
        if let Some(token) = legacy_token {
            if tokens.set(&clean, &token).is_ok() {
                record.url = Some(clean);
                record.has_token = true;
                write_record(path, &record)?;
            } else {
                notice = Some(TokenNotice::LegacyPlaintext);
            }
        } else if record.has_token {
            match tokens.get(stored) {
                Ok(Some(token)) => url = Some(join_token(stored, &token)),
                Ok(None) | Err(KeyringUnavailable) => notice = Some(TokenNotice::PasteToken),
            }
        }
    }

    Ok(Some(RestoredConnection {
        mode: record.mode,
        folder: record.folder,
        url,
        notice,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    #[derive(Default)]
    struct FakeKeyring {
        entries: RefCell<HashMap<String, String>>,
        unavailable: bool,
    }

    impl FakeKeyring {
        fn unavailable() -> Self {
            Self {
                unavailable: true,
                ..Self::default()
            }
        }

        fn check(&self) -> Result<(), KeyringUnavailable> {
            if self.unavailable {
                return Err(KeyringUnavailable);
            }
            Ok(())
        }
    }

    impl TokenStore for FakeKeyring {
        fn get(&self, account: &str) -> Result<Option<String>, KeyringUnavailable> {
            self.check()?;
            Ok(self.entries.borrow().get(account).cloned())
        }

        fn set(&self, account: &str, token: &str) -> Result<(), KeyringUnavailable> {
            self.check()?;
            self.entries
                .borrow_mut()
                .insert(account.into(), token.into());
            Ok(())
        }

        fn delete(&self, account: &str) -> Result<(), KeyringUnavailable> {
            self.check()?;
            self.entries.borrow_mut().remove(account);
            Ok(())
        }
    }

    const FULL: &str = "wss://vps.example:8080/ws?token=s3cr3t";
    const CLEAN: &str = "wss://vps.example:8080/ws";
    const LEGACY: &str =
        r#"{"mode":"remote","folder":null,"url":"wss://vps.example:8080/ws?token=s3cr3t"}"#;

    fn temp_file() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("last_connection.json");
        (dir, path)
    }

    fn save_remote(path: &Path, tokens: &FakeKeyring, url: &str) -> bool {
        save(path, tokens, "remote".into(), None, Some(url.into())).unwrap()
    }

    #[test]
    fn splits_and_rejoins_the_token() {
        assert_eq!(split_token(FULL), (CLEAN.into(), Some("s3cr3t".into())));
        assert_eq!(join_token(CLEAN, "s3cr3t"), FULL);

        let (clean, token) = split_token("ws://h/ws?a=1&token=x%2By&b=2#f");
        assert_eq!(clean, "ws://h/ws?a=1&b=2#f");
        assert_eq!(token.as_deref(), Some("x%2By"));
        assert_eq!(
            join_token(&clean, "x%2By"),
            "ws://h/ws?a=1&b=2&token=x%2By#f"
        );

        assert_eq!(split_token(CLEAN), (CLEAN.into(), None));
        assert_eq!(split_token("ws://h/ws?token="), ("ws://h/ws".into(), None));
    }

    #[test]
    fn saved_token_goes_to_the_keyring_and_comes_back() {
        let (_dir, path) = temp_file();
        let tokens = FakeKeyring::default();
        assert!(save_remote(&path, &tokens, FULL));

        let json = std::fs::read_to_string(&path).unwrap();
        assert!(!json.contains("s3cr3t"));
        let restored = load(&path, &tokens).unwrap().unwrap();
        assert_eq!(restored.url.as_deref(), Some(FULL));
        assert_eq!(restored.notice, None);
    }

    #[test]
    fn without_keyring_the_token_is_not_written() {
        let (_dir, path) = temp_file();
        let tokens = FakeKeyring::unavailable();
        assert!(!save_remote(&path, &tokens, FULL));

        let json = std::fs::read_to_string(&path).unwrap();
        assert!(!json.contains("s3cr3t"));
        let restored = load(&path, &tokens).unwrap().unwrap();
        assert_eq!(restored.url.as_deref(), Some(CLEAN));
        assert_eq!(restored.notice, Some(TokenNotice::PasteToken));
    }

    #[test]
    fn replacing_the_connection_deletes_the_old_token() {
        let (_dir, path) = temp_file();
        let tokens = FakeKeyring::default();
        save_remote(&path, &tokens, FULL);
        save(&path, &tokens, "local".into(), Some("/srv".into()), None).unwrap();
        assert!(tokens.entries.borrow().is_empty());
    }

    #[test]
    fn old_file_is_migrated_to_the_keyring() {
        let (_dir, path) = temp_file();
        std::fs::write(&path, LEGACY).unwrap();
        let tokens = FakeKeyring::default();

        let restored = load(&path, &tokens).unwrap().unwrap();
        assert_eq!(restored.url.as_deref(), Some(FULL));
        assert_eq!(restored.notice, None);
        assert!(!std::fs::read_to_string(&path).unwrap().contains("s3cr3t"));
        assert_eq!(tokens.get(CLEAN).unwrap().as_deref(), Some("s3cr3t"));
    }

    #[test]
    fn failed_migration_keeps_the_old_file() {
        let (_dir, path) = temp_file();
        std::fs::write(&path, LEGACY).unwrap();

        let restored = load(&path, &FakeKeyring::unavailable()).unwrap().unwrap();
        assert_eq!(restored.url.as_deref(), Some(FULL));
        assert_eq!(restored.notice, Some(TokenNotice::LegacyPlaintext));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), LEGACY);
    }
}
