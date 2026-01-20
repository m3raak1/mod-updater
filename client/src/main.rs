use common::{Manifest, ModFile, calculate_hash_and_size, select_modpack};
use directories::{BaseDirs, ProjectDirs};
use inquire::{Select, Text};
use serde::{Deserialize, Serialize};
use url::Url;
use std::fmt;
use std::{fs, sync::OnceLock};
use std::path::{Path, PathBuf};
use std::io::Write;
use anyhow::{Context, Result};
use indicatif::{ProgressBar, ProgressStyle};
use futures_util::StreamExt;

#[derive(Debug, Deserialize, Serialize)]
struct AppConfig {
    http: String,
    mods_dir: PathBuf
}

static CONFIG: OnceLock<AppConfig> = OnceLock::new();

#[tokio::main]
async fn main() -> Result<()> {
    init_config();

    println!("🔍 Conectando ao servidor em {}...", get_config().http);
    fs::create_dir_all(&get_config().mods_dir)?;

    let client = reqwest::Client::new();
    let manifest_url = format!("{}/manifest", get_config().http);
    let server_manifest: Manifest = client.get(&manifest_url).send().await?.json().await?;

    println!("📜 O servidor possui {} mods.", server_manifest.mods.len());

    let local_files = list_local_files()?;

    let mut to_download = Vec::new();
    let mut to_delete = Vec::new();

    for remote_mod in &server_manifest.mods {
        let needs_download = match local_files.iter().find(|m| m.name == remote_mod.name) {
            Some(local_mod) => local_mod.hash != remote_mod.hash,
            None => true, // Não existe
        };

        if needs_download {
            to_download.push(remote_mod);
        }
    }

    println!("{:#?}", to_download);

    for local_mod in &local_files {
        if !server_manifest.mods.iter().any(|m| m.name == local_mod.name) {
            to_delete.push(local_mod);
        }
    }

    if to_download.is_empty() && to_delete.is_empty() {
        println!("✅ Tudo atualizado!");
        return Ok(());
    }

    for mod_file in to_delete {
        let path = Path::new(&get_config().mods_dir).join(&mod_file.name);
        println!("🗑️ Removendo obsoleto: {}", mod_file.name);
        fs::remove_file(path)?;
    }

    if !to_download.is_empty() {
        println!("⬇️ Baixando {} arquivos...", to_download.len());
        let pb = ProgressBar::new(to_download.len() as u64);
        pb.set_style(ProgressStyle::default_bar()
            .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} ({msg})")?
            .progress_chars("#>-"));

        for mod_file in to_download {
            pb.set_message(mod_file.name.clone());
            download_file(&client, mod_file).await?;
            pb.inc(1);
        }
        pb.finish_with_message("Download concluído");
    }

    println!("✨ Sincronização finalizada com sucesso!");
    Ok(())
}

fn get_config_path() -> PathBuf {
    if let Some(proj_dirs) = ProjectDirs::from("com", "mera", "modpack-updater") { 
        let config_dir = proj_dirs.config_dir();
        
        if !config_dir.exists() {
            fs::create_dir_all(config_dir).expect("Falha ao criar pasta de config");
        }

        return config_dir.join("config.json");
    }

    PathBuf::from("config.json")
}

#[derive(Debug, Clone, PartialEq)]
pub enum Launcher {
    Vanilla,
    TLauncher,
    CurseForge,
    Modrinth,
    Custom
}

impl Launcher {
    pub fn as_str(&self) -> &'static str {
        match self {
            Launcher::Vanilla => "Minecraft Original",
            Launcher::TLauncher => "TLauncher",
            Launcher::CurseForge => "CurseForge App",
            Launcher::Modrinth => "Modrinth App",
            Launcher::Custom => "Custom",
        }
    }
}

#[derive(Debug, Clone)]
pub struct MinePath {
    pub launcher: Launcher,
    pub path: PathBuf
}

impl fmt::Display for MinePath {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} -> {}", self.launcher.as_str(), self.path.to_string_lossy())
    }
}

pub fn find_mine_dir() -> Result<Vec<MinePath>> {
    let base_dirs = BaseDirs::new().context("Não foi possível encontrar os diretórios do usuário")?;
    let home = base_dirs.home_dir();

    let paths_to_check = vec![
        #[cfg(target_os = "windows")]
        MinePath { 
            launcher: Launcher::Vanilla, 
            path: base_dirs.config_dir().join(".minecraft") 
        },
        
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        MinePath { 
            launcher: Launcher::Vanilla, 
            path: home.join(".minecraft") 
        },

        #[cfg(target_os = "windows")]
        MinePath { 
            launcher: Launcher::TLauncher, 
            path: base_dirs.config_dir().join(".minecraft").join("versions")
        },
        
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        MinePath { 
            launcher: Launcher::TLauncher, 
            path: home.join(".minecraft").join("versions")
        },

        #[cfg(target_os = "windows")]
        MinePath { 
            launcher: Launcher::CurseForge, 
            path: home.join("curseforge").join("minecraft").join("Instances") 
        },
        
        #[cfg(target_os = "linux")]
        MinePath { 
            launcher: Launcher::CurseForge, 
            path: home.join("curseforge").join("minecraft").join("Instances") 
        },

        #[cfg(target_os = "windows")]
        MinePath { 
            launcher: Launcher::Modrinth, 
            path: base_dirs.data_local_dir().join("com.modrinth.app").join("profiles") 
        },
        
        #[cfg(target_os = "linux")]
        MinePath { 
            launcher: Launcher::Modrinth, 
            path: base_dirs.data_dir().join("com.modrinth.app").join("profiles") 
        }
    ];

    let mut valid_launchers = Vec::new();

    for launcher in paths_to_check {
        if launcher.path.exists() {
            valid_launchers.push(launcher);
        }
    }

    valid_launchers.push(MinePath {
        launcher: Launcher::Custom,
        path: PathBuf::new()
    });

    Ok(valid_launchers)
}

fn get_custom_mods_dir() -> PathBuf {
    loop {
        let path_str = Text::new("Caminho da pasta 'mods': ")
            .with_help_message("Ex: C:/Games/Minecraft/mods")
            .prompt()
            .unwrap_or_default();

        let path = PathBuf::from(&path_str);
        if path.exists() && path.is_dir() {
            return path;
        } else {
            println!("Caminho inválido ou não existe. Tente novamente.");
        }
    }
}

fn create_config() -> AppConfig {
    let ip = Text::new("Host IP: ").prompt().expect("Error ou cancelado pelo usuario.");

    let launchers = find_mine_dir().unwrap_or_else(|_| vec![
        MinePath { launcher: Launcher::Custom, path: PathBuf::new() }
    ]);

    let mine_dir = Select::new("Onde está seu Minecraft?", launchers)
        .prompt()
        .expect("Cancelado.");

    let mods_dir: PathBuf = match mine_dir.launcher {
        Launcher::Custom => get_custom_mods_dir(),
        Launcher::Vanilla => mine_dir.path,
        _ => select_modpack(&mine_dir.path).expect("Erro ao carregar modpacks")
    };

    AppConfig { http: format!("http://{}:3000", ip), mods_dir: mods_dir.join("mods") }
}

fn write_config(config: &AppConfig, path: &Path) {
    let json = serde_json::to_string_pretty(config).expect("Falha ao serializar config");
    fs::write(path, json).expect("Falha ao salvar arquivo de config no disco");
    println!("✅ Configuração salva em: {:?}", path);
}

fn init_config() {
    let config_path = get_config_path();

    // Tenta ler o arquivo
    let config: AppConfig = match fs::read_to_string(&config_path) {
        Ok(content) => {
            // Tenta fazer o parse do JSON
            match serde_json::from_str::<AppConfig>(&content) {
                Ok(loaded_config) => {
                    // Arquivo válido! Agora perguntamos se quer mudar
                    // Dica: Use opções claras, não só "S" ou "N"
                    let options = vec!["🚀 Iniciar com configuração atual", "⚙️ Refazer configuração"];
                    
                    match Select::new("O que deseja fazer?", options).prompt().unwrap_or("🚀 Iniciar...") {
                        "⚙️ Refazer configuração" => {
                            let new_config = create_config();
                            write_config(&new_config, &config_path);
                            new_config
                        },
                        _ => loaded_config // Retorna a config carregada
                    }
                },
                Err(_) => {
                    println!("⚠️ O arquivo de configuração está corrompido.");
                    println!("♻️ Recriando configuração...");
                    let new_config = create_config();
                    write_config(&new_config, &config_path);
                    new_config
                }
            }
        },
        Err(_) => {
            // Arquivo não existe
            let new_config = create_config();
            write_config(&new_config, &config_path);
            new_config
        }
    };

    if CONFIG.set(config).is_err() {
        panic!("Erro interno: Configuração inicializada duas vezes.");
    };
}

fn get_config() -> &'static AppConfig {
    CONFIG.get().expect("Configuração não foi inicializada!")
}

async fn download_file(client: &reqwest::Client, mod_file: &ModFile) -> Result<()> {
    let base_url = Url::parse(&get_config().http)?;
    let url = base_url.join("files/")?.join(&mod_file.name)?;
    let res = client.get(url).send().await?;
    let res = res.error_for_status()?;
    let path = Path::new(&get_config().mods_dir).join(&mod_file.name);
    
    let mut file = fs::File::create(path)?;
    let mut stream = res.bytes_stream();

    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        file.write_all(&chunk)?;
    }
    Ok(())
}

fn list_local_files() -> Result<Vec<ModFile>> {
    let mut mods = Vec::new();
    for entry in fs::read_dir(&get_config().mods_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) == Some("jar") {
            let (hash, size) = calculate_hash_and_size(&path)?;
            mods.push(ModFile {
                name: entry.file_name().to_string_lossy().to_string(),
                hash,
                size,
            });
        }
    }
    Ok(mods)
}