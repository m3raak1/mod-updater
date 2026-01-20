use anyhow::{Context, bail};
use inquire::Select;
use serde::{Deserialize, Serialize};
use sha2::{Sha256, Digest};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ModFile {
    pub name: String,
    pub hash: String,
    pub size: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Manifest {
    pub mods: Vec<ModFile>,
}

pub fn calculate_hash_and_size(path: &Path) -> io::Result<(String, u64)> {
    let mut file = fs::File::open(path)?;
    let metadata = file.metadata()?;
    let mut hasher = Sha256::new();
    let mut buffer = [0; 1024];

    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 { break; }
        hasher.update(&buffer[..count]);
    }

    Ok((hex::encode(hasher.finalize()), metadata.len()))
}

fn get_modpacks(mine_dir: &Path) -> Vec<String> {
    let mut modpacks = Vec::new();

    let entries = walkdir::WalkDir::new(mine_dir)
        .min_depth(1)
        .max_depth(1);

    for entry in entries.into_iter().filter_map(|e| e.ok()) {
        if entry.file_type().is_dir() {
            let path = entry.path();
            if path.join("mods").exists() {
                if let Some(name) = entry.file_name().to_str() {
                    modpacks.push(name.to_owned());
                }
            }
        }
    }

    modpacks
}

pub fn select_modpack(mine_dir: &Path) -> anyhow::Result<PathBuf> {
    let modpacks = get_modpacks(mine_dir);
    if modpacks.is_empty() {
        bail!("Nenhum modpack foi encontrado. Verifique o caminho: {}", mine_dir.to_string_lossy());
    }

    let ans = Select::new("Selecione o modpack:", modpacks)
        .with_help_message("Use as setas ↑↓ para mover, Enter para selecionar")
        .with_page_size(10)
        .prompt()
        .context("Falha ao exibir o seletor ou usuário cancelou (Ctrl+C)")?;
            
    Ok(Path::new(mine_dir).join(ans))
}