use axum::extract::State;
use axum::{routing::get, Router, Json};
use inquire::Text;
use tower_http::services::ServeDir;
use common::{Manifest, ModFile, calculate_hash_and_size};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::RwLock; // Importante: RwLock assíncrono do Tokio
use std::time::SystemTime;
use std::fs;

// Estrutura para guardar o Cache
#[derive(Clone, Debug)]
struct CachedManifest {
    last_modified: SystemTime, // Quando a pasta foi alterada pela última vez?
    data: Manifest,            // O JSON pronto
}

#[derive(Clone)]
struct AppState {
    mods_dir: PathBuf,
    // O Cache é opcional (None no inicio) e protegido por Arc e RwLock
    cache: Arc<RwLock<Option<CachedManifest>>>, 
}

#[tokio::main]
async fn main() {
    let input_path = Text::new("Caminho da pasta 'mods': ")
        .with_help_message("Ex: /home/user/.minecraft/versions/X/mods")
        .prompt()
        .expect("Cancelado.");
    
    let mods_dir = Path::new(&input_path).to_path_buf();

    // Validar se o caminho existe antes de iniciar
    if !mods_dir.exists() || !mods_dir.is_dir() {
        eprintln!("❌ Erro: O caminho informado não existe ou não é uma pasta.");
        return;
    }

    let shared_state = AppState {
        mods_dir: mods_dir.clone(),
        cache: Arc::new(RwLock::new(None)), // Começa vazio
    };

    let app = Router::new()
        .route("/manifest", get(generate_manifest))
        // Serve os arquivos estáticos (download)
        .nest_service("/files", ServeDir::new(&mods_dir)) 
        .with_state(shared_state);

    let addr = SocketAddr::from(([0, 0, 0, 0], 3000));
    println!("🚀 Servidor OTIMIZADO rodando em http://{}/", addr);
    println!("📂 Servindo mods de: {:?}", mods_dir);

    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

async fn generate_manifest(State(state): State<AppState>) -> Json<Manifest> {
    // 1. Verificar a data de modificação da pasta no Sistema Operacional
    let folder_metadata = fs::metadata(&state.mods_dir).expect("Falha ao ler metadados da pasta");
    let current_modified_time = folder_metadata.modified().unwrap_or(SystemTime::now());

    // 2. TENTATIVA DE LEITURA (Rápida)
    {
        // Adquire apenas acesso de leitura
        let cache_read = state.cache.read().await;
        
        if let Some(cached) = &*cache_read {
            // Se o cache existe E a data da pasta não mudou
            if cached.last_modified == current_modified_time {
                println!("⚡ Cache hit! Retornando manifesto da memória.");
                return Json(cached.data.clone());
            }
        }
        println!("⚠️ Cache miss ou pasta modificada. Recalculando...");
    } // O acesso de leitura é solto aqui

    // 3. TENTATIVA DE ESCRITA (Lenta - só acontece se mudou algo)
    // Adquire acesso exclusivo de escrita
    let mut cache_write = state.cache.write().await;

    // Double-check: Pode ser que outra thread tenha atualizado enquanto esperávamos o lock de escrita
    if let Some(cached) = &*cache_write {
        if cached.last_modified == current_modified_time {
             return Json(cached.data.clone());
        }
    }

    // --- LÓGICA PESADA (Hashing) ---
    let mut mods = Vec::new();
    let entries = walkdir::WalkDir::new(&state.mods_dir).min_depth(0);
    
    for entry in entries.into_iter().filter_map(|e| e.ok()) {
        if entry.file_type().is_file() {
            let path = entry.path();
            if let Some(extension) = path.extension() {
                if extension == "jar" {
                    // Aqui é a parte lenta
                    if let Ok((hash, size)) = calculate_hash_and_size(path) {
                        let name = path.file_name().unwrap().to_string_lossy().to_string();
                        mods.push(ModFile { name, hash, size });
                    }
                }
            }
        }
    }

    let manifest = Manifest { mods };

    // Atualiza o cache
    *cache_write = Some(CachedManifest {
        last_modified: current_modified_time,
        data: manifest.clone()
    });

    println!("✅ Manifesto atualizado e cacheado.");
    Json(manifest)
}