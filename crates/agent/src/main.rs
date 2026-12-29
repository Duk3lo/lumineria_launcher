mod api;
mod backups;
mod docker;
mod error;
mod github;
mod installer;
mod invites;
mod jar_check;
mod own_mods;
mod public_server;
mod publication;
mod published;
mod publisher;
mod runtime;
mod system;
mod trash;
mod users;
mod validation;

use crate::api::utils::{expand_tilde, normalize_base_url};
use clap::{Parser, Subcommand};
use std::net::SocketAddr;
use std::path::Path;
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "lumineria-agent",
    about = "Agente de control para el stack de Lumineria"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum UserCommand {
    /// Crea una persona y muestra su clave (solo esta vez).
    Add {
        name: String,
    },
    /// Revoca la clave de una persona.
    Remove {
        name: String,
    },
    List,
}

// Se construye una sola vez al arrancar: el tamaño da igual.
#[allow(clippy::large_enum_variant)]
#[derive(Subcommand)]
enum Command {
    /// Claves personales para compartir este agente con gente de confianza.
    User {
        /// Carpeta del agente (la misma que en `serve`).
        #[arg(long, default_value = ".")]
        root: PathBuf,
        #[command(subcommand)]
        action: UserCommand,
    },
    CheckDeps {
        #[arg(long)]
        install: bool,
        /// Carpeta del agente: si falta packwiz se instala en `<root>/.tools`.
        #[arg(long, default_value = ".")]
        root: PathBuf,
    },
    Serve {
        #[arg(long, default_value = ".")]
        root: PathBuf,
        #[arg(long, default_value = "127.0.0.1:8080")]
        bind: String,
        #[arg(long)]
        vps_ssh_host: Option<String>,
        /// Publicar en GitHub Pages (`usuario/repositorio`) en vez de un VPS. El token
        /// se lee de `<root>/.github_token`.
        #[arg(long, conflicts_with = "vps_ssh_host", value_parser = parse_github_repo)]
        github_repo: Option<String>,
        #[arg(long, default_value = "~/lumineria")]
        vps_remote_base: String,
        /// URL pública base con la que los jugadores descargan los packs
        /// (p. ej. https://lumineria.duckdns.org). Por defecto
        /// `https://<acme-domain>` o `localhost`.
        #[arg(long, alias = "public-url")]
        domain: Option<String>,
        #[arg(long)]
        token: Option<String>,
        /// Carpeta local que se publica en la web (destino "Local").
        /// Por defecto `<root>/public`.
        #[arg(long)]
        web_root: Option<PathBuf>,
        /// Sirve el web root a los jugadores en esta dirección, en un listener
        /// separado del WebSocket (p. ej. 0.0.0.0:8443).
        #[arg(long)]
        public_bind: Option<SocketAddr>,
        /// Dominio para HTTPS automático con Let's Encrypt (TLS-ALPN-01).
        /// Sin él, la web pública va por HTTP plano.
        #[arg(long, requires = "public_bind", value_parser = parse_domain)]
        acme_domain: Option<String>,
        /// Email de contacto para Let's Encrypt.
        #[arg(long, requires = "acme_domain", value_parser = parse_email)]
        acme_email: Option<String>,
        /// Caché de certificados y cuenta ACME. Por defecto `<root>/.acme`.
        #[arg(long, requires = "acme_domain")]
        acme_cache: Option<PathBuf>,
        /// Usa el entorno de pruebas de Let's Encrypt (certificado no válido).
        #[arg(long, requires = "acme_domain")]
        acme_staging: bool,
    },
}

fn parse_github_repo(raw: &str) -> Result<String, String> {
    let repo = raw.trim();
    github::validate_repo(repo)?;
    Ok(repo.to_string())
}

fn parse_domain(raw: &str) -> Result<String, String> {
    let domain = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    let valid_label = |label: &str| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    };
    if domain.len() > 253 || !domain.contains('.') || !domain.split('.').all(valid_label) {
        return Err(format!("dominio inválido: '{raw}'"));
    }
    Ok(domain)
}

fn parse_email(raw: &str) -> Result<String, String> {
    let email = raw.trim();
    match email.split_once('@') {
        Some((user, host))
            if !user.is_empty()
                && host.contains('.')
                && !email.chars().any(|c| c.is_whitespace() || c.is_control()) =>
        {
            Ok(email.to_string())
        }
        _ => Err(format!("email inválido: '{raw}'")),
    }
}

fn generate_token() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 24];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();
    let cli = Cli::parse();

    match cli.command {
        Command::User { root, action } => {
            let root = system::absolute_root(&root)?;
            match action {
                UserCommand::Add { name } => {
                    let token = users::add(&root, &name, generate_token())?;
                    println!("Clave de {name} (guárdala, no se vuelve a mostrar):\n{token}");
                }
                UserCommand::Remove { name } => {
                    users::remove(&root, &name)?;
                    println!("Clave de {name} revocada.");
                }
                UserCommand::List => {
                    for name in users::names(&root)? {
                        println!("{name}");
                    }
                }
            }
        }

        Command::CheckDeps { install, root } => {
            system::packwiz::init(&system::absolute_root(&root)?);
            system::deps::check_and_maybe_install(install).await?
        }

        Command::Serve {
            root,
            bind,
            vps_ssh_host,
            github_repo,
            vps_remote_base,
            domain,
            token,
            web_root,
            public_bind,
            acme_domain,
            acme_email,
            acme_cache,
            acme_staging,
        } => {
            let root = system::absolute_root(&root)?;
            installer::installer::init_cache(root.join(".cache"));
            let web_root = match web_root {
                Some(path) => std::path::absolute(path)?,
                None => root.join("public"),
            };
            let domain = match (domain, &acme_domain) {
                (Some(domain), _) => normalize_base_url(&domain),
                (None, Some(acme)) => format!("https://{acme}"),
                (None, None) => normalize_base_url("localhost"),
            };
            let public_server = public_bind.map(|bind| public_server::PublicServer {
                bind,
                web_root: web_root.clone(),
                acme: acme_domain.map(|domain| public_server::AcmeOptions {
                    domain,
                    email: acme_email,
                    cache_dir: acme_cache.unwrap_or_else(|| root.join(".acme")),
                    staging: acme_staging,
                }),
            });
            let provided = token.or_else(|| std::env::var("LUMINERIA_TOKEN").ok());
            let token = match provided {
                Some(token) => {
                    let prefix: String = token.chars().take(6).collect();
                    tracing::warn!("🔑 Token del agente: {prefix}… (proporcionado)");
                    token
                }
                None => {
                    // Si lo generamos nosotros, mostrarlo es la única forma de usarlo.
                    let token = generate_token();
                    tracing::warn!("🔑 Token del agente generado: {token}");
                    tracing::warn!(
                        "   Pásalo con --token o LUMINERIA_TOKEN para no verlo en los logs."
                    );
                    token
                }
            };
            tracing::warn!("   Conectá con: ws://host:puerto/ws (cabecera 'Authorization: Bearer <token>' o ?token=<token>)");
            let github_target = github_repo.and_then(|repo| {
                let Some(token) = github::load_token(&root) else {
                    tracing::warn!(
                        "Falta el token de GitHub en {}: se publica solo en local",
                        github::token_path(&root).display()
                    );
                    return None;
                };
                Some(publisher::PublishTarget::Github {
                    repo,
                    token,
                    base_path: expand_tilde(&vps_remote_base),
                    web_root: web_root.clone(),
                })
            });
            let publish_target = match vps_ssh_host {
                _ if github_target.is_some() => github_target.expect("comprobado arriba"),
                Some(host) => {
                    let web_root = "/var/www/html";
                    publisher::validate_ssh_target(&host, &vps_remote_base, web_root)
                        .map_err(anyhow::Error::msg)?;
                    publisher::PublishTarget::Ssh {
                        ssh_host: host,
                        remote_base: vps_remote_base,
                        web_root: web_root.to_string(),
                    }
                }
                None => publisher::PublishTarget::LocalFs {
                    base_path: expand_tilde(&vps_remote_base),
                    web_root: web_root.clone(),
                },
            };
            if public_server.is_some() {
                invites::enable(&root, &web_root)?;
            }
            let control = api::ws::serve(root, bind, publish_target, domain, token, web_root);
            let serving = async {
                match public_server {
                    Some(config) => {
                        tokio::try_join!(control, public_server::serve(config)).map(|_| ())
                    }
                    None => control.await,
                }
            };
            tokio::select! {
                result = serving => result?,
                _ = tokio::signal::ctrl_c() => {
                    tracing::info!("Cerrando: deteniendo los servidores en modo Java directo...");
                    runtime::shutdown().await;
                }
            }
        }
    }

    Ok(())
}

fn build_file_tree<'a>(
    base_dir: &'a Path,
    rel_path: &'a str,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Vec<protocol::FileNode>> + Send + 'a>> {
    Box::pin(async move {
        let mut nodes = Vec::new();
        let target = if rel_path.is_empty() {
            base_dir.to_path_buf()
        } else {
            base_dir.join(rel_path)
        };

        if let Ok(mut entries) = tokio::fs::read_dir(target).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                let name = entry.file_name().to_string_lossy().to_string();

                // Ocultamos la carpeta interna de git y el archivo temporal de packwiz si existen
                if name == ".git" || name == "packwiz.exe" {
                    continue;
                }

                let is_dir = entry.file_type().await.map(|t| t.is_dir()).unwrap_or(false);
                let new_rel = if rel_path.is_empty() {
                    name.clone()
                } else {
                    format!("{}/{}", rel_path, name)
                };

                let children = if is_dir {
                    Some(build_file_tree(base_dir, &new_rel).await)
                } else {
                    None
                };

                nodes.push(protocol::FileNode {
                    name,
                    is_dir,
                    path: new_rel,
                    children,
                });
            }
        }

        // Ordenar: Carpetas primero, luego orden alfabético
        nodes.sort_by(|a, b| match (a.is_dir, b.is_dir) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        });

        nodes
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(["lumineria-agent", "serve"].iter().chain(args))
    }

    #[test]
    fn serve_flags_for_local_event() {
        let cli = parse(&[
            "--public-bind",
            "0.0.0.0:8443",
            "--acme-domain",
            "Lumineria.duckdns.org",
            "--acme-email",
            "admin@example.org",
            "--acme-staging",
            "--web-root",
            "/srv/web",
        ])
        .unwrap();
        let Command::Serve {
            public_bind,
            acme_domain,
            acme_email,
            acme_staging,
            acme_cache,
            web_root,
            domain,
            ..
        } = cli.command
        else {
            panic!("se esperaba serve");
        };
        assert_eq!(public_bind, Some("0.0.0.0:8443".parse().unwrap()));
        assert_eq!(acme_domain.as_deref(), Some("lumineria.duckdns.org"));
        assert_eq!(acme_email.as_deref(), Some("admin@example.org"));
        assert!(acme_staging);
        assert_eq!(acme_cache, None);
        assert_eq!(web_root, Some(PathBuf::from("/srv/web")));
        assert_eq!(domain, None);
    }

    #[test]
    fn public_url_is_alias_of_domain() {
        let cli = parse(&["--public-url", "https://lumineria.duckdns.org"]).unwrap();
        let Command::Serve { domain, .. } = cli.command else {
            panic!("se esperaba serve");
        };
        assert_eq!(domain.as_deref(), Some("https://lumineria.duckdns.org"));
    }

    #[test]
    fn rejects_invalid_or_incomplete_public_flags() {
        assert!(parse(&["--public-bind", "8443"]).is_err());
        assert!(parse(&["--acme-domain", "lumineria.duckdns.org"]).is_err());
        for domain in ["bad domain", "-x.org", "localhost"] {
            assert!(parse(&["--public-bind", "0.0.0.0:8443", "--acme-domain", domain]).is_err());
        }
        assert!(parse(&["--acme-staging"]).is_err());
        assert!(parse(&[
            "--public-bind",
            "0.0.0.0:8443",
            "--acme-domain",
            "a.org",
            "--acme-email",
            "no-es-email"
        ])
        .is_err());
    }
}
