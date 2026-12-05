use super::listing;
use super::listing::{collect_mods_with_sides, remove_client_only_files};
use super::mods::{detect_add_source, resolve_meta_folder, upload_own_jar};
use super::sides::{apply_default_sides, change_mod_side, suggest_default_side};
use crate::api::state::AppState;
use crate::publisher::PublishTarget;
use protocol::ServerEvent;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio::sync::{Mutex, RwLock};

fn test_state(root: &Path) -> AppState {
    AppState {
        root: Arc::new(root.to_path_buf()),
        publish_target: Arc::new(RwLock::new(PublishTarget::LocalFs {
            base_path: root.join("pub"),
            web_root: root.join("web"),
        })),
        local_web_root: Arc::new(root.join("web")),
        domain: Arc::new(RwLock::new("http://localhost".to_string())),
        token: Arc::new("t".to_string()),
        busy: Arc::new(Mutex::new(HashSet::new())),
    }
}

/// Crea `<root>/<id>/packwiz` con un mod con .pw.toml y un archivo suelto.
fn pack_with_files(root: &Path, id: &str) -> std::path::PathBuf {
    let pack = root.join(id).join("packwiz");
    std::fs::create_dir_all(pack.join("mods")).unwrap();
    std::fs::create_dir_all(pack.join("resourcepacks")).unwrap();
    std::fs::write(
        pack.join("mods/jei.pw.toml"),
        "name = \"JEI\"\nfilename = \"jei.jar\"\nside = \"both\"\n",
    )
    .unwrap();
    std::fs::write(pack.join("resourcepacks/pack.zip"), b"zip").unwrap();
    std::fs::write(
            pack.join("index.toml"),
            "hash-format = \"sha256\"\n\n[[files]]\nfile = \"resourcepacks/pack.zip\"\nhash = \"abc\"\n",
        )
        .unwrap();
    pack
}

#[test]
fn detect_add_source_picks_the_right_backend() {
    assert_eq!(
        detect_add_source("https://www.curseforge.com/minecraft/mc-mods/jei"),
        ("cf", None)
    );
    assert_eq!(
        detect_add_source("https://modrinth.com/mod/sodium"),
        ("modrinth", None)
    );
    assert_eq!(detect_add_source("  sodium  "), ("modrinth", None));
    assert_eq!(
        detect_add_source("https://example.org/dl/mod-1.0.jar?x=1"),
        ("url", Some("mod-1.0".to_string()))
    );
    assert_eq!(
        detect_add_source("https://example.org/"),
        ("url", Some("archivo".to_string()))
    );
}

#[test]
fn resolve_meta_folder_maps_categories() {
    assert_eq!(resolve_meta_folder(""), None);
    assert_eq!(resolve_meta_folder(" Auto "), None);
    assert_eq!(resolve_meta_folder("raiz"), Some(".".to_string()));
    assert_eq!(resolve_meta_folder("mods"), Some("mods".to_string()));
}

#[test]
fn category_for_path_uses_first_folder() {
    assert_eq!(listing::category_for_path("mods/jei.pw.toml"), "mods");
    assert_eq!(listing::category_for_path("options.txt"), "options.txt");
    assert_eq!(listing::category_for_path(""), "root");
    assert_eq!(listing::category_for_path("/x"), "root");
}

#[test]
fn suggest_default_side_knows_obvious_files() {
    assert_eq!(suggest_default_side("plugins/a.jar"), Some("server"));
    assert_eq!(suggest_default_side("ShaderPacks/x.zip"), Some("client"));
    assert_eq!(suggest_default_side("config/options.txt"), Some("client"));
    assert_eq!(suggest_default_side("server.properties"), Some("server"));
    assert_eq!(suggest_default_side("config/mod.toml"), None);
    assert_eq!(suggest_default_side("mods/a.jar"), None);
}

#[tokio::test]
async fn apply_default_sides_updates_meta_toml_and_index() {
    let tmp = tempfile::tempdir().unwrap();
    let pack = pack_with_files(tmp.path(), "s1");
    let mut files = vec![
        protocol::PackwizMod {
            name: "pack.zip".into(),
            filename: "resourcepacks/pack.zip".into(),
            toml_path: "resourcepacks/pack.zip".into(),
            side: "both".into(),
            category: "resourcepacks".into(),
        },
        protocol::PackwizMod {
            name: "JEI".into(),
            filename: "jei.jar".into(),
            toml_path: "mods/jei.pw.toml".into(),
            side: "both".into(),
            category: "mods".into(),
        },
    ];
    apply_default_sides(&pack, &mut files).await;

    assert_eq!(files[0].side, "client");
    assert_eq!(files[1].side, "both", "sin sugerencia, no se toca");
    let index = std::fs::read_to_string(pack.join("index.toml")).unwrap();
    assert!(index.contains("meta.side = \"client\""));
}

#[tokio::test]
async fn list_flow_reads_mods_sides_and_loose_files() {
    let tmp = tempfile::tempdir().unwrap();
    let pack = pack_with_files(tmp.path(), "s1");
    let mods = collect_mods_with_sides(&pack).await;

    let jei = mods.iter().find(|m| m.name == "JEI").unwrap();
    assert_eq!(jei.filename, "mods/jei.jar");
    assert_eq!(jei.category, "mods");
    assert_eq!(jei.side, "both");
    assert!(mods.iter().any(|m| m.filename == "resourcepacks/pack.zip"));
    assert!(!mods.iter().any(|m| m.filename == "index.toml"));
}

#[tokio::test]
async fn add_flow_stores_own_jar_with_meta() {
    let tmp = tempfile::tempdir().unwrap();
    let pack = tmp.path().join("s1/packwiz");
    std::fs::create_dir_all(pack.join("mods")).unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();

    upload_own_jar(
        &pack,
        &pack.join("mods"),
        "s1",
        "mio.jar",
        b"jar",
        "http://x",
        &tx,
    )
    .await;

    assert!(pack.join("mods/mio.pw.toml").exists());
    let mods = collect_mods_with_sides(&pack).await;
    assert!(mods.iter().any(|m| m.filename == "mods/mio.jar"));
}

async fn next_ack(rx: &mut mpsc::UnboundedReceiver<ServerEvent>) -> ServerEvent {
    loop {
        let event = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv())
            .await
            .expect("tiempo agotado esperando eventos")
            .expect("canal cerrado");
        if matches!(event, ServerEvent::Ack { .. } | ServerEvent::Error { .. }) {
            return event;
        }
    }
}

#[tokio::test]
async fn change_side_flow_edits_meta_toml_and_index() {
    let tmp = tempfile::tempdir().unwrap();
    let pack = pack_with_files(tmp.path(), "s1");
    let state = test_state(tmp.path());
    let (tx, mut rx) = mpsc::unbounded_channel();

    change_mod_side(
        &state,
        &tx,
        "s1".into(),
        "mods/jei.pw.toml".into(),
        "server".into(),
    )
    .await;
    assert!(matches!(
        next_ack(&mut rx).await,
        ServerEvent::Ack { ok: true, .. }
    ));
    let meta = std::fs::read_to_string(pack.join("mods/jei.pw.toml")).unwrap();
    assert!(meta.contains("side = \"server\"") && !meta.contains("\"both\""));

    change_mod_side(
        &state,
        &tx,
        "s1".into(),
        "resourcepacks/pack.zip".into(),
        "client".into(),
    )
    .await;
    assert!(matches!(
        next_ack(&mut rx).await,
        ServerEvent::Ack { ok: true, .. }
    ));
    let index = std::fs::read_to_string(pack.join("index.toml")).unwrap();
    assert!(index.contains("meta.side = \"client\""));
}

#[tokio::test]
async fn change_side_rejects_invalid_side_and_traversal() {
    let tmp = tempfile::tempdir().unwrap();
    pack_with_files(tmp.path(), "s1");
    let state = test_state(tmp.path());
    let (tx, mut rx) = mpsc::unbounded_channel();

    change_mod_side(
        &state,
        &tx,
        "s1".into(),
        "mods/jei.pw.toml".into(),
        "otro".into(),
    )
    .await;
    assert!(matches!(next_ack(&mut rx).await, ServerEvent::Error { .. }));
    change_mod_side(
        &state,
        &tx,
        "s1".into(),
        "../../etc/x".into(),
        "client".into(),
    )
    .await;
    assert!(matches!(next_ack(&mut rx).await, ServerEvent::Error { .. }));
}

#[tokio::test]
async fn delete_flow_removes_client_only_files_from_server() {
    let tmp = tempfile::tempdir().unwrap();
    let pack = pack_with_files(tmp.path(), "s1");
    let server = tmp.path().join("s1/server");
    std::fs::create_dir_all(server.join("mods")).unwrap();
    std::fs::write(server.join("mods/jei.jar"), b"jar").unwrap();
    std::fs::write(server.join("mods/otro.jar"), b"jar").unwrap();
    // Marcar JEI como solo cliente.
    std::fs::write(
        pack.join("mods/jei.pw.toml"),
        "name = \"JEI\"\nfilename = \"jei.jar\"\nside = \"client\"\n",
    )
    .unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();

    remove_client_only_files(&server, &pack, "s1", &tx).await;

    assert!(!server.join("mods/jei.jar").exists());
    assert!(server.join("mods/otro.jar").exists());
}
