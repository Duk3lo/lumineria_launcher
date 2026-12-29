//! Dos máquinas publican en un GitHub de mentira que vive en memoria.

use super::*;
use crate::publisher;
use axum::body::Bytes;
use axum::extract::State as Shared;
use axum::http::{Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex as SyncMutex, OnceLock};

type Tree = BTreeMap<String, String>;

#[derive(Default)]
struct Fake {
    blobs: HashMap<String, Vec<u8>>,
    trees: Vec<Tree>,
    /// Árbol y padre de cada commit.
    commits: Vec<(usize, Option<String>)>,
    heads: HashMap<String, String>,
}

type SharedFake = Arc<SyncMutex<Fake>>;

fn number(id: &str) -> usize {
    id[1..].parse().unwrap()
}

async fn api(Shared(fake): Shared<SharedFake>, method: Method, uri: Uri, body: Bytes) -> Response {
    let mut fake = fake.lock().unwrap();
    let path = uri.path().trim_start_matches("/repos/");
    let mut parts = path.splitn(3, '/');
    let repo = format!("{}/{}", parts.next().unwrap(), parts.next().unwrap());
    let rest = parts.next().unwrap_or_default();
    let input: Value = serde_json::from_slice(&body).unwrap_or_default();
    let ok = |value: Value| axum::Json(value).into_response();
    let fail = |code: StatusCode, message: &str| {
        (code, axum::Json(json!({ "message": message }))).into_response()
    };
    if let Some(sha) = rest.strip_prefix("git/blobs/") {
        return fake.blobs[sha].clone().into_response();
    }
    if let Some(id) = rest.strip_prefix("git/commits/") {
        return ok(json!({"tree": {"sha": format!("t{}", fake.commits[number(id)].0)}}));
    }
    if let Some(id) = rest.strip_prefix("git/trees/") {
        let items: Vec<_> = fake.trees[number(id)]
            .iter()
            .map(|(path, sha)| {
                json!({"path": path, "type": "blob", "mode": "100644", "sha": sha,
                       "size": fake.blobs[sha].len()})
            })
            .collect();
        return ok(json!({ "tree": items }));
    }
    match (method.as_str(), rest) {
        ("GET", "") => ok(json!({"default_branch": "main"})),
        ("GET", "git/ref/heads/main") => match fake.heads.get(&repo) {
            Some(head) => ok(json!({"object": {"sha": head}})),
            None => fail(StatusCode::NOT_FOUND, "Not Found"),
        },
        ("PUT", _) => {
            let sha = git_blob_sha(b"\n");
            fake.blobs.insert(sha.clone(), b"\n".to_vec());
            fake.trees.push(Tree::from([(".nojekyll".into(), sha)]));
            let tree = fake.trees.len() - 1;
            fake.commits.push((tree, None));
            let head = format!("c{}", fake.commits.len() - 1);
            fake.heads.insert(repo, head);
            ok(json!({}))
        }
        ("POST", "git/blobs") => {
            let content = input["content"].as_str().unwrap();
            let bytes = if input["encoding"] == "base64" {
                STANDARD.decode(content).unwrap()
            } else {
                content.as_bytes().to_vec()
            };
            let sha = git_blob_sha(&bytes);
            fake.blobs.insert(sha.clone(), bytes);
            ok(json!({ "sha": sha }))
        }
        ("POST", "git/trees") => {
            let mut tree = input["base_tree"]
                .as_str()
                .map(|id| fake.trees[number(id)].clone())
                .unwrap_or_default();
            for item in input["tree"].as_array().unwrap() {
                let path = item["path"].as_str().unwrap().to_string();
                if let Some(text) = item["content"].as_str() {
                    let sha = git_blob_sha(text.as_bytes());
                    fake.blobs.insert(sha.clone(), text.as_bytes().to_vec());
                    tree.insert(path, sha);
                } else if let Some(sha) = item["sha"].as_str() {
                    tree.insert(path, sha.to_string());
                } else {
                    tree.remove(&path);
                }
            }
            fake.trees.push(tree);
            ok(json!({"sha": format!("t{}", fake.trees.len() - 1)}))
        }
        ("POST", "git/commits") => {
            let parent = input["parents"][0].as_str().map(str::to_string);
            let tree = number(input["tree"].as_str().unwrap());
            fake.commits.push((tree, parent));
            ok(json!({"sha": format!("c{}", fake.commits.len() - 1)}))
        }
        ("PATCH", _) => {
            let sha = input["sha"].as_str().unwrap().to_string();
            assert_eq!(input["force"], false);
            if fake.commits[number(&sha)].1.as_ref() != fake.heads.get(&repo) {
                return fail(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "Update is not a fast forward",
                );
            }
            fake.heads.insert(repo, sha);
            ok(json!({}))
        }
        _ => fail(StatusCode::CONFLICT, "ya activo"),
    }
}

/// Un servidor para todas las pruebas: cada una usa su propio repositorio.
fn fake_github() {
    static START: OnceLock<()> = OnceLock::new();
    START.get_or_init(|| {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        crate::github::TEST_API.set(url).unwrap();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Runtime::new().unwrap();
            runtime.block_on(async {
                let app = axum::Router::new()
                    .fallback(api)
                    .with_state(SharedFake::default());
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                axum::serve(listener, app).await.unwrap();
            });
        });
    });
}

struct Machine {
    dir: tempfile::TempDir,
    busy: Mutex<HashSet<String>>,
    target: PublishTarget,
}

impl Machine {
    fn new(repo: &str) -> Self {
        fake_github();
        let dir = tempfile::tempdir().unwrap();
        let target = PublishTarget::Github {
            repo: repo.into(),
            token: Secret("t".into()),
            base_path: dir.path().join("lumineria_packwiz"),
            web_root: dir.path().join("public"),
        };
        std::fs::create_dir_all(dir.path().join(DATABASE)).unwrap();
        Self {
            dir,
            busy: Mutex::default(),
            target,
        }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn path(&self, id: &str, rel: &str) -> PathBuf {
        self.root().join(id).join("packwiz").join(rel)
    }

    fn read(&self, id: &str, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.path(id, rel)).ok()
    }

    fn write(&self, id: &str, rel: &str, text: &str) {
        write_atomic(&self.path(id, rel), text.as_bytes()).unwrap();
    }

    /// Proyecto creado a mano en esta máquina.
    fn project(&self, id: &str) {
        self.write(id, "pack.toml", "name = \"p\"\n[index]\nhash = \"1\"\n");
        self.write(id, "index.toml", "1");
        self.write(id, "mods/a.pw.toml", "a");
        std::fs::write(
            self.root().join(id).join("server.env"),
            "RUNTIME=\"pack_only\"\n",
        )
        .unwrap();
    }

    async fn pull_with(&self, options: Options<'_>) -> Report {
        pull(self.root(), &self.busy, &self.target, options)
            .await
            .unwrap()
    }

    async fn pull(&self) -> Report {
        self.pull_with(Options::default()).await
    }

    /// Los mismos pasos que `PublishJob`, sin packwiz.
    async fn publish(&self, id: &str, parent: Option<String>) -> Result<()> {
        let entry = serde_json::from_value(json!({
            "title": id, "mc_version": "1.21.1", "version_id": "fabric-0.16.0",
            "java_version": 21, "loader_name": "Fabric", "loader_url": "",
            "packwiz_url": format!("https://x/{id}/pack.toml"), "image": ""
        }))?;
        let database = self.root().join(DATABASE);
        crate::installer::packwiz_db::upsert_entry(&database, id, entry).await?;
        let server_dir = self.root().join(id);
        let pack_dir = server_dir.join("packwiz");
        let done = Done::Pack {
            server_dir: &server_dir,
            key: id,
            snapshot: snapshot(&pack_dir).await?,
        };
        let head =
            publisher::publish_packwiz(&self.target, &pack_dir, &database, id, parent.as_deref())
                .await?;
        Record::new(id, &pack_dir).save(&server_dir)?;
        published(self.root(), &self.target, head, done)
    }

    async fn sync_and_publish(&self, id: &str) {
        let head = self.pull().await.head;
        self.publish(id, head).await.unwrap();
    }
}

#[tokio::test]
async fn publicar_no_borra_los_packs_de_otra_persona() {
    let (ana, beto) = (Machine::new("o/dos"), Machine::new("o/dos"));
    ana.project("uno");
    ana.sync_and_publish("uno").await;

    beto.project("dos");
    let report = beto.pull().await;
    assert_eq!(report.changes, ["uno añadido"]);
    assert_eq!(beto.read("uno", "mods/a.pw.toml").as_deref(), Some("a"));
    let env = std::fs::read_to_string(beto.root().join("uno/server.env")).unwrap();
    let env = EnvFile::parse(&env);
    assert_eq!(env.get("RUNTIME"), Some("pack_only"));
    assert_eq!(env.get("ENGINE_BUILD"), Some("0.16.0"));
    beto.publish("dos", report.head).await.unwrap();

    assert_eq!(ana.pull().await.changes, ["dos añadido"]);
    assert_eq!(read_catalog(&ana.root().join(DATABASE)).len(), 2);
    // Sin novedades no hay nada que contar.
    assert!(ana.pull().await.changes.is_empty());
}

#[tokio::test]
async fn junta_cambios_de_archivos_distintos() {
    let (ana, beto) = (Machine::new("o/mezcla"), Machine::new("o/mezcla"));
    ana.project("p");
    ana.sync_and_publish("p").await;
    beto.pull().await;

    ana.write("p", "mods/b.pw.toml", "b");
    std::fs::remove_file(ana.path("p", "mods/a.pw.toml")).unwrap();
    ana.sync_and_publish("p").await;

    beto.write("p", "mods/c.pw.toml", "c");
    let report = beto.pull().await;
    assert!(report.conflicts.is_empty() && report.warnings.is_empty());
    assert_eq!(report.refresh.len(), 1);
    assert_eq!(beto.read("p", "mods/a.pw.toml"), None);
    assert_eq!(beto.read("p", "mods/b.pw.toml").as_deref(), Some("b"));
    assert_eq!(beto.read("p", "mods/c.pw.toml").as_deref(), Some("c"));

    beto.sync_and_publish("p").await;
    ana.pull().await;
    assert_eq!(ana.read("p", "mods/c.pw.toml").as_deref(), Some("c"));
}

#[tokio::test]
async fn un_conflicto_deja_lo_publicado_y_guarda_lo_propio() {
    let (ana, beto) = (Machine::new("o/choque"), Machine::new("o/choque"));
    ana.project("p");
    ana.sync_and_publish("p").await;
    beto.pull().await;
    ana.write("p", "mods/a.pw.toml", "de ana");
    ana.sync_and_publish("p").await;
    beto.write("p", "mods/a.pw.toml", "de beto");

    let report = beto.pull().await;
    assert_eq!(report.conflicts, ["p"]);
    assert_eq!(beto.read("p", "mods/a.pw.toml").as_deref(), Some("de ana"));
    let trash = Trash::new(beto.root()).list().await.unwrap();
    assert_eq!(trash.len(), 1);
}

#[tokio::test]
async fn publicar_sobre_una_revision_vieja_se_rechaza() {
    let (ana, beto) = (Machine::new("o/carrera"), Machine::new("o/carrera"));
    ana.project("uno");
    ana.sync_and_publish("uno").await;
    let old = beto.pull().await.head;
    ana.write("uno", "mods/b.pw.toml", "b");
    ana.sync_and_publish("uno").await;

    beto.project("dos");
    let error = beto.publish("dos", old).await.unwrap_err();
    assert!(
        format!("{error:#}").contains("otra persona publicó"),
        "{error:#}"
    );
    // El catálogo local quedó con «dos»: la siguiente sincronización lo corrige.
    failed(beto.root(), &beto.target);
    beto.pull().await;
    assert!(!read_catalog(&beto.root().join(DATABASE)).contains_key("dos"));
    beto.sync_and_publish("dos").await;
}

#[tokio::test]
async fn un_pack_borrado_aqui_solo_vuelve_si_se_pide() {
    let (ana, beto) = (Machine::new("o/borrado"), Machine::new("o/borrado"));
    ana.project("p");
    ana.sync_and_publish("p").await;
    beto.pull().await;
    std::fs::remove_dir_all(beto.root().join("p")).unwrap();
    ana.write("p", "mods/b.pw.toml", "b");
    ana.sync_and_publish("p").await;

    beto.pull().await;
    assert!(!beto.root().join("p").exists());
    let options = Options {
        restore: true,
        ..Options::default()
    };
    assert_eq!(beto.pull_with(options).await.changes, ["p añadido"]);
}

#[tokio::test]
async fn retirar_un_pack_conserva_las_copias_locales() {
    let (ana, beto) = (Machine::new("o/retirado"), Machine::new("o/retirado"));
    ana.project("p");
    ana.sync_and_publish("p").await;
    beto.pull().await;

    let database = ana.root().join(DATABASE);
    let head = ana.pull().await.head;
    crate::installer::packwiz_db::remove_entry(&database, "p")
        .await
        .unwrap();
    let head = publisher::unpublish_packwiz(&ana.target, &database, "p", head.as_deref())
        .await
        .unwrap();
    publication::forget(&ana.root().join("p"), "p");
    published(ana.root(), &ana.target, head, Done::Removed("p")).unwrap();
    assert!(ana.pull().await.changes.is_empty());

    assert_eq!(beto.pull().await.changes.len(), 1);
    assert!(beto.path("p", "pack.toml").is_file());
    assert!(!beto.root().join("p").join(publication::BASE_FILE).exists());
}

#[tokio::test]
async fn un_proyecto_ocupado_se_deja_para_despues() {
    let (ana, beto) = (Machine::new("o/ocupado"), Machine::new("o/ocupado"));
    ana.project("p");
    ana.sync_and_publish("p").await;
    beto.pull().await;
    ana.write("p", "mods/b.pw.toml", "b");
    ana.sync_and_publish("p").await;

    beto.busy.lock().await.insert("p".into());
    beto.pull().await;
    assert_eq!(beto.read("p", "mods/b.pw.toml"), None);
    beto.busy.lock().await.clear();
    beto.pull().await;
    assert_eq!(beto.read("p", "mods/b.pw.toml").as_deref(), Some("b"));
}

#[tokio::test]
async fn una_copia_sin_referencia_se_conserva() {
    let (ana, beto) = (Machine::new("o/antigua"), Machine::new("o/antigua"));
    ana.project("p");
    ana.sync_and_publish("p").await;
    beto.project("p");
    beto.write("p", "mods/a.pw.toml", "de beto");
    let report = beto.pull().await;
    assert_eq!(report.warnings.len(), 1);
    assert_eq!(beto.read("p", "mods/a.pw.toml").as_deref(), Some("de beto"));
}

#[test]
fn rechaza_rutas_peligrosas() {
    for path in [
        "../x",
        "/etc/passwd",
        "a/../b",
        "a\\b",
        "C:/x",
        ".git/config",
        "a//b",
        "",
    ] {
        assert!(!safe_path(path), "{path}");
    }
    assert!(safe_path("mods/a.pw.toml"));
}

#[test]
fn las_versiones_van_y_vuelven() {
    let entry = |loader: &str, version: &str| -> ModpackEntry {
        serde_json::from_value(json!({
            "title": "T", "mc_version": "1.20.1", "version_id": version, "java_version": 17,
            "loader_name": loader, "loader_url": "", "packwiz_url": "p", "image": ""
        }))
        .unwrap()
    };
    let forge = Meta::from_entry(&entry("Forge", "1.20.1-forge-47.3.0")).unwrap();
    assert_eq!(forge.engine_build(), "1.20.1-47.3.0");
    let fabric = Meta::from_entry(&entry("Fabric", "fabric-0.16.0")).unwrap();
    assert_eq!(fabric.engine_build(), "0.16.0");
    assert!(Meta::from_entry(&entry("Paper", "paper-1")).is_err());
}
