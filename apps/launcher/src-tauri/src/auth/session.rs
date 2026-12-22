use crate::auth::microsoft::{ms_refresh_session, now_ts};
use crate::auth::models::{AccountStore, AuthSession};
use crate::error::LauncherError;
use keyring::Entry;
use tauri::{AppHandle, Manager};

// Serializa la lectura y escritura conjunta del archivo de cuentas y el llavero.
static STORE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn lock_store() -> Result<std::sync::MutexGuard<'static, ()>, LauncherError> {
    STORE_LOCK
        .lock()
        .map_err(|_| LauncherError::Other("No se pudo acceder a las cuentas.".into()))
}

const SERVICE_NAME: &str = "Lumineria Launcher";
const LEGACY_ACCOUNTS_KEY: &str = "accounts";
const LEGACY_KEY: &str = "current_session";
const MARGEN_SEGUNDOS: i64 = 60;
/// Máximo de caracteres por entrada del llavero (el límite real de Windows es 2560 bytes UTF-16).
const MAX_CARACTERES_TROZO: usize = 1000;

fn entry(key: &str) -> Result<Entry, LauncherError> {
    Ok(Entry::new(SERVICE_NAME, key)?)
}

fn refresh_token_key(account_id: &str) -> String {
    format!("rt:{account_id}")
}

/// Clave de un trozo concreto cuando el token no cabe en una sola entrada.
fn chunk_key(account_id: &str, indice: usize) -> String {
    format!("rt:{account_id}:{indice}")
}

/// Trocea `texto` en trozos de como mucho `max_chars` caracteres (no bytes),
/// para no superar el límite de tamaño del llavero (keyring en Windows).
fn partir_en_trozos(texto: &str, max_chars: usize) -> Vec<String> {
    let caracteres: Vec<char> = texto.chars().collect();
    caracteres
        .chunks(max_chars.max(1))
        .map(|trozo| trozo.iter().collect())
        .collect()
}

/// Interpreta el marcador `chunks:N` que indica cuántos trozos hay guardados.
fn parse_marcador(valor: &str) -> Option<usize> {
    valor.strip_prefix("chunks:")?.parse().ok()
}

fn leer_clave(key: &str) -> Option<String> {
    entry(key).ok()?.get_password().ok()
}

/// Número de trozos que dice el marcador actual (0 si el token va en una sola entrada).
fn trozos_guardados(account_id: &str) -> usize {
    leer_clave(&refresh_token_key(account_id))
        .as_deref()
        .and_then(parse_marcador)
        .unwrap_or(0)
}

/// Borra los trozos `rt:{id}:i` para i en [desde, hasta).
fn borrar_trozos(account_id: &str, desde: usize, hasta: usize) {
    for i in desde..hasta {
        if let Ok(e) = entry(&chunk_key(account_id, i)) {
            let _ = e.delete_credential();
        }
    }
}

fn save_refresh_token(account_id: &str, refresh_token: &str) -> Result<(), LauncherError> {
    let anteriores = trozos_guardados(account_id);
    let trozos = partir_en_trozos(refresh_token, MAX_CARACTERES_TROZO);

    // Primero los datos nuevos y solo después el marcador, así un fallo a medias
    // no deja un marcador que apunte a trozos inexistentes. Los trozos antiguos
    // se borran al final y solo sobreescribiendo, nunca antes de guardar.
    let conservados = match trozos.as_slice() {
        [] => {
            delete_refresh_token(account_id);
            return Ok(());
        }
        [unico] => {
            entry(&refresh_token_key(account_id))?.set_password(unico)?;
            0
        }
        varios => {
            for (i, trozo) in varios.iter().enumerate() {
                entry(&chunk_key(account_id, i))?.set_password(trozo)?;
            }
            entry(&refresh_token_key(account_id))?
                .set_password(&format!("chunks:{}", varios.len()))?;
            varios.len()
        }
    };
    borrar_trozos(account_id, conservados, anteriores);
    Ok(())
}

fn load_refresh_token(account_id: &str) -> String {
    let Some(valor) = leer_clave(&refresh_token_key(account_id)) else {
        return String::new();
    };
    let Some(numero) = parse_marcador(&valor) else {
        return valor;
    };
    let mut token = String::new();
    for i in 0..numero {
        match leer_clave(&chunk_key(account_id, i)) {
            Some(trozo) => token.push_str(&trozo),
            None => return String::new(),
        }
    }
    token
}

fn delete_refresh_token(account_id: &str) {
    borrar_trozos(account_id, 0, trozos_guardados(account_id));
    if let Ok(e) = entry(&refresh_token_key(account_id)) {
        let _ = e.delete_credential();
    }
}

fn accounts_meta_path(app: &AppHandle) -> Result<std::path::PathBuf, LauncherError> {
    let dir = app.path().app_config_dir()?;
    std::fs::create_dir_all(&dir)?;
    Ok(dir.join("accounts.json"))
}

fn write_store(app: &AppHandle, store: &AccountStore) -> Result<(), LauncherError> {
    for account in &store.accounts {
        if account.auth_flow != "offline" && !account.refresh_token.is_empty() {
            save_refresh_token(&account.account_id(), &account.refresh_token)?;
        }
    }

    let mut sanitized = store.clone();
    for account in sanitized.accounts.iter_mut() {
        account.refresh_token = String::new();
    }

    let raw = serde_json::to_string_pretty(&sanitized)?;
    Ok(std::fs::write(accounts_meta_path(app)?, raw)?)
}

fn read_store(app: &AppHandle) -> Result<AccountStore, LauncherError> {
    let path = accounts_meta_path(app)?;
    if !path.exists() {
        return migrate_legacy(app);
    }
    let raw = std::fs::read_to_string(&path)?;
    let mut store: AccountStore = serde_json::from_str(&raw)?;
    for account in store.accounts.iter_mut() {
        if account.auth_flow == "offline" {
            continue;
        }
        account.refresh_token = load_refresh_token(&account.account_id());
    }
    Ok(store)
}

fn migrate_legacy(app: &AppHandle) -> Result<AccountStore, LauncherError> {
    if let Ok(raw) = entry(LEGACY_ACCOUNTS_KEY)?.get_password() {
        if let Ok(store) = serde_json::from_str::<AccountStore>(&raw) {
            write_store(app, &store)?;
            let _ = entry(LEGACY_ACCOUNTS_KEY)?.delete_credential();
            return Ok(store);
        }
    }

    let legacy = entry(LEGACY_KEY)?;
    let raw = match legacy.get_password() {
        Ok(raw) => raw,
        Err(keyring::Error::NoEntry) => return Ok(AccountStore::default()),
        Err(_) => {
            eprintln!("No se pudo consultar el llavero antiguo. Se permite iniciar sesión local.");
            return Ok(AccountStore::default());
        }
    };

    let session: AuthSession = serde_json::from_str(&raw)?;
    let store = AccountStore {
        active_id: Some(session.account_id()),
        accounts: vec![session],
    };
    write_store(app, &store)?;
    let _ = legacy.delete_credential();
    Ok(store)
}

impl AccountStore {
    fn position_of(&self, id: &str) -> Option<usize> {
        self.accounts.iter().position(|a| a.account_id() == id)
    }

    pub fn active(&self) -> Option<&AuthSession> {
        let id = self.active_id.as_deref()?;
        self.accounts.iter().find(|a| a.account_id() == id)
    }

    fn upsert(&mut self, session: AuthSession) {
        match self.position_of(&session.account_id()) {
            Some(i) => self.accounts[i] = session,
            None => self.accounts.push(session),
        }
    }

    fn normalize_active(&mut self) {
        let vigente = self
            .active_id
            .as_deref()
            .is_some_and(|id| self.position_of(id).is_some());
        if !vigente {
            self.active_id = self.accounts.first().map(|a| a.account_id());
        }
    }
}

#[tauri::command(async)]
pub fn list_accounts(app: AppHandle) -> Result<AccountStore, LauncherError> {
    let _guard = lock_store()?;
    read_store(&app)
}

#[tauri::command(async)]
pub fn add_account(app: AppHandle, session: AuthSession) -> Result<AccountStore, LauncherError> {
    let _guard = lock_store()?;
    let mut store = read_store(&app)?;
    store.active_id = Some(session.account_id());
    store.upsert(session);
    write_store(&app, &store)?;
    Ok(store)
}

#[tauri::command(async)]
pub fn remove_account(app: AppHandle, id: String) -> Result<AccountStore, LauncherError> {
    let _guard = lock_store()?;
    let mut store = read_store(&app)?;
    store.accounts.retain(|a| a.account_id() != id);
    delete_refresh_token(&id);
    if store.active_id.as_deref() == Some(id.as_str()) {
        store.active_id = None;
    }
    store.normalize_active();
    write_store(&app, &store)?;
    Ok(store)
}

#[tauri::command(async)]
pub fn set_active_account(app: AppHandle, id: String) -> Result<AccountStore, LauncherError> {
    let _guard = lock_store()?;
    let mut store = read_store(&app)?;
    if store.position_of(&id).is_none() {
        return Err(LauncherError::NotFound(format!(
            "La cuenta {id} ya no existe"
        )));
    }
    store.active_id = Some(id);
    write_store(&app, &store)?;
    Ok(store)
}

#[tauri::command]
pub async fn restore_accounts(app: AppHandle) -> Result<AccountStore, LauncherError> {
    let store = list_accounts(app.clone())?;
    refresh_active(&app, store).await
}

async fn refresh_active(
    app: &AppHandle,
    store: AccountStore,
) -> Result<AccountStore, LauncherError> {
    let session = match store.active() {
        Some(s) => s.clone(),
        None => return Ok(store),
    };

    if session.auth_flow == "offline" {
        return Ok(store);
    }
    if session.expires_at > now_ts() + MARGEN_SEGUNDOS {
        return Ok(store);
    }

    let nueva = ms_refresh_session(
        session.refresh_token.clone(),
        Some(session.auth_flow.clone()),
    )
    .await
    .map_err(LauncherError::Network)?;
    let _guard = lock_store()?;
    let mut actual = read_store(app)?;
    if actual.active().is_some_and(|a| {
        a.account_id() == session.account_id()
            && a.refresh_token == session.refresh_token
            && a.expires_at == session.expires_at
    }) {
        actual.upsert(nueva);
        write_store(app, &actual)?;
    }
    Ok(actual)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sesion(uuid: &str, user: &str) -> AuthSession {
        AuthSession {
            username: user.into(),
            uuid: uuid.into(),
            access_token: String::new(),
            user_type: "msa".into(),
            refresh_token: String::new(),
            expires_at: 0,
            owns_minecraft: true,
            auth_flow: "device_code".into(),
        }
    }

    #[test]
    fn upsert_inserta_y_reemplaza_por_id() {
        let mut s = AccountStore::default();
        s.upsert(sesion("1", "a"));
        s.upsert(sesion("2", "b"));
        s.upsert(sesion("1", "a2"));
        assert_eq!(s.accounts.len(), 2);
        assert_eq!(s.accounts[0].username, "a2");
    }

    #[test]
    fn partir_en_trozos_respeta_limite_en_caracteres() {
        assert!(partir_en_trozos("", 1000).is_empty());
        assert_eq!(partir_en_trozos("abc", 1000), vec!["abc".to_string()]);

        let exacto = "a".repeat(1000);
        assert_eq!(partir_en_trozos(&exacto, 1000).len(), 1);

        let un_mas = "a".repeat(1001);
        let trozos = partir_en_trozos(&un_mas, 1000);
        assert_eq!(trozos.len(), 2);
        assert_eq!(trozos[0].chars().count(), 1000);
        assert_eq!(trozos[1].chars().count(), 1);
    }

    #[test]
    fn partir_en_trozos_no_corta_caracteres_multibyte() {
        let original = "ñ".repeat(2500);
        let trozos = partir_en_trozos(&original, 1000);
        assert_eq!(trozos.len(), 3);
        assert!(trozos.iter().all(|t| t.chars().count() <= 1000));
        assert_eq!(trozos.concat(), original);
    }

    #[test]
    fn parse_marcador_reconoce_solo_el_formato_chunks() {
        assert_eq!(parse_marcador("chunks:3"), Some(3));
        assert_eq!(parse_marcador("chunks:0"), Some(0));
        assert_eq!(parse_marcador("chunks:x"), None);
        assert_eq!(parse_marcador("M.C507_BAY.0.abc"), None);
    }

    #[test]
    fn normalize_active_elige_primera_si_no_vigente() {
        let mut s = AccountStore::default();
        s.normalize_active();
        assert_eq!(s.active_id, None);

        s.upsert(sesion("1", "a"));
        s.upsert(sesion("2", "b"));
        s.active_id = Some("msa:zzz".into());
        s.normalize_active();
        assert_eq!(s.active_id.as_deref(), Some("msa:1"));

        s.active_id = Some("msa:2".into());
        s.normalize_active();
        assert_eq!(s.active_id.as_deref(), Some("msa:2"));
        assert_eq!(s.active().unwrap().username, "b");
    }
}
