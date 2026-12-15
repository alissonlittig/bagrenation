// Bagre DJ no app (S-1580): acha o endereço do áudio de um vídeo com o yt-dlp e devolve para a página tocar
// num <audio> (sem player de vídeo). O yt-dlp não vem junto do app: no 1º uso o app baixa a release oficial
// (github.com/yt-dlp/yt-dlp, yt-dlp_win.zip, a versão em pasta, que abre bem mais rápido que o .exe único) para a
// pasta de dados do app, confere o SHA-256 contra o SHA2-256SUMS da mesma release e extrai com o tar.exe do Windows.
// Se falhar (o YouTube mudou), tenta de novo e baixa a release mais nova (no máximo a cada 30 min; S-2943); se ainda falhar, a página
// pula a música. O endereço é preso ao IP deste PC: cada um resolve o seu; o servidor só guarda o id do vídeo.
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager};

const NO_WINDOW: u32 = 0x0800_0000; // CREATE_NO_WINDOW: nada de janela de console piscando
const REL: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/";
const ZIP: &str = "yt-dlp_win.zip";
static SETUP: Mutex<()> = Mutex::new(());
// S-2943 (1.9.8): antes era 1 atualização por sessão (AtomicBool). O app fica dias aberto na bandeja: quando o YouTube
// mudava de novo, o yt-dlp velho errava toda música até alguém fechar o app. Agora: no máximo 1 busca de versão nova a
// cada 30 min depois de um erro, e todo dia (SHA2-256SUMS com mais de 20 h) confere se saiu versão nova antes de tocar.
static LAST_FRESH: Mutex<Option<Instant>> = Mutex::new(None);
const FRESH_GAP: Duration = Duration::from_secs(30 * 60);
const DAILY: Duration = Duration::from_secs(20 * 3600);
static TRIED_DAILY: AtomicBool = AtomicBool::new(false);

fn may_refresh() -> bool { // pode buscar versão nova agora? (marca a tentativa)
    let mut g = LAST_FRESH.lock().unwrap_or_else(|e| e.into_inner());
    if g.map_or(true, |t| t.elapsed() >= FRESH_GAP) { *g = Some(Instant::now()); true } else { false }
}

/// yt-dlp para usar agora: o atual; se a conferência diária venceu, busca a release mais nova antes (sem falhar por isso).
fn exe_now(root: &Path) -> Result<PathBuf, String> {
    let old = std::fs::metadata(root.join("SHA2-256SUMS")).and_then(|m| m.modified()).ok()
        .and_then(|t| t.elapsed().ok()).map_or(false, |a| a > DAILY);
    if old && !TRIED_DAILY.swap(true, Relaxed) {
        let r = ensure(root, true);
        TRIED_DAILY.store(false, Relaxed);
        if let Ok(e) = r { return Ok(e); }
        let _ = filetime_touch(&root.join("SHA2-256SUMS")); // "já é o mais novo" ou sem rede: confere de novo amanhã
    }
    ensure(root, false)
}

fn filetime_touch(p: &Path) -> std::io::Result<()> {
    let f = std::fs::OpenOptions::new().append(true).open(p)?;
    f.set_modified(std::time::SystemTime::now())
}

// Erro passageiro do YouTube ("Sign in to confirm you're not a bot", 403, rede): vale tentar de novo em alguns segundos.
// Medido no S-2943: o mesmo vídeo que deu "not a bot" baixou na tentativa seguinte.
fn transient(e: &str) -> bool {
    !(e.contains("Video unavailable") || e.contains("Private video") || e.contains("grande demais") || e.contains("id inválido") || e.contains("demorou demais"))
}

/// Baixa com até 3 tentativas (pausa de 2 s e 5 s) e, se ainda falhar, atualiza o yt-dlp (no máximo a cada 30 min) e tenta mais 1.
fn fetch_retry(root: &Path, id: &str) -> Result<Vec<u8>, String> {
    let exe = exe_now(root)?;
    let mut last = String::new();
    for (i, wait) in [0u64, 2, 5].iter().enumerate() {
        if i > 0 { std::thread::sleep(Duration::from_secs(*wait)); }
        match fetch(&exe, id) {
            Ok(b) => return Ok(b),
            Err(e) if !transient(&e) => return Err(e),
            Err(e) => last = e,
        }
    }
    if may_refresh() {
        if let Ok(new) = ensure(root, true) { return fetch(&new, id); }
    }
    Err(last)
}

fn run(cmd: &mut Command, secs: u64) -> Result<String, String> {
    let mut child = cmd.creation_flags(NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().map_err(|e| e.to_string())?;
    let end = Instant::now() + Duration::from_secs(secs);
    while child.try_wait().map_err(|e| e.to_string())?.is_none() {
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            return Err("demorou demais".into());
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(err.lines().filter(|l| l.contains("ERROR")).last().unwrap_or(err.trim()).chars().take(300).collect())
    }
}

fn curl(url: &str, to: &Path) -> Result<(), String> { // curl.exe vem no Windows 10/11
    run(Command::new("curl.exe").args(["-sSfL", "--max-time", "180", "-o"]).arg(to).arg(url), 190).map(|_| ())
}

// Baixa a release mais nova se ainda não tem (ou se `fresh` e a do GitHub é outra). Cada versão fica na própria pasta
// (<sha>/), e `atual` diz qual vale: uma busca em andamento nunca perde o programa no meio da troca.
fn ensure(root: &Path, fresh: bool) -> Result<PathBuf, String> {
    let _one = SETUP.lock().unwrap_or_else(|e| e.into_inner()); // dois pedidos no 1º uso não baixam duas vezes
    let cur = std::fs::read_to_string(root.join("atual")).unwrap_or_default().trim().to_owned();
    let exe_of = |h: &str| root.join(h).join("yt-dlp.exe");
    if !fresh && !cur.is_empty() && exe_of(&cur).exists() {
        return Ok(exe_of(&cur));
    }
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let (zip, sums) = (root.join("baixando.zip"), root.join("SHA2-256SUMS"));
    curl(&format!("{REL}SHA2-256SUMS"), &sums)?;
    let want = std::fs::read_to_string(&sums).map_err(|e| e.to_string())?.lines()
        .find_map(|l| l.strip_suffix(&format!(" {ZIP}")).map(|h| h.trim().to_lowercase()))
        .ok_or("SHA2-256SUMS sem yt-dlp_win.zip")?;
    let h = want.get(..16).ok_or("SHA-256 curto")?.to_owned();
    if exe_of(&h).exists() {
        if h == cur && fresh {
            return Err("o yt-dlp já é o mais novo".into());
        }
    } else {
        curl(&format!("{REL}{ZIP}"), &zip)?;
        let got = format!("{:x}", Sha256::digest(std::fs::read(&zip).map_err(|e| e.to_string())?));
        if got != want {
            let _ = std::fs::remove_file(&zip);
            return Err("yt-dlp baixado não confere com o SHA-256 da release".into());
        }
        let tmp = root.join(format!("{h}.part"));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
        run(Command::new("tar.exe").arg("-xf").arg(&zip).arg("-C").arg(&tmp), 120)?;
        let _ = std::fs::remove_file(&zip);
        if !tmp.join("yt-dlp.exe").exists() {
            return Err("o zip do yt-dlp veio sem yt-dlp.exe".into());
        }
        std::fs::rename(&tmp, root.join(&h)).map_err(|e| e.to_string())?;
    }
    std::fs::write(root.join("atual"), &h).map_err(|e| e.to_string())?;
    if !cur.is_empty() && cur != h {
        let _ = std::fs::remove_dir_all(root.join(&cur)); // versão velha; se estiver em uso, fica para a próxima troca
    }
    Ok(exe_of(&h))
}

fn resolve(exe: &Path, id: &str) -> Result<String, String> {
    let out = run(Command::new(exe).args(["-f", "bestaudio", "-g", "--no-playlist", "--no-warnings", "--no-progress", "--"])
        .arg(format!("https://www.youtube.com/watch?v={id}")), 40)?;
    out.lines().find(|l| l.starts_with("https://")).map(str::to_owned).ok_or_else(|| "sem endereço de áudio".into())
}

// S-2777 (1.9.6): o DJ toca 1 vez e manda o som pela call. Para o som entrar no Web Audio a página precisa dos bytes
// (o servidor do YouTube não manda CORS): o yt-dlp baixa o áudio inteiro (em pedaços, sem a trava de velocidade) e
// devolve os bytes crus. Teto de 160 MB (mix de ~2 h); acima disso recusa.
fn fetch(exe: &Path, id: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut child = Command::new(exe)
        .args(["-f", "bestaudio[ext=webm]/bestaudio", "-o", "-", "--no-playlist", "--no-warnings", "--no-progress", "--quiet", "--no-part", "--"])
        .arg(format!("https://www.youtube.com/watch?v={id}"))
        .creation_flags(NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().map_err(|e| e.to_string())?;
    let mut out = child.stdout.take().ok_or("sem saída")?;
    let mut err = child.stderr.take().ok_or("sem saída de erro")?;
    let eh = std::thread::spawn(move || { let mut s = String::new(); let _ = err.read_to_string(&mut s); s });
    let oh = std::thread::spawn(move || -> Result<Vec<u8>, String> {
        let mut buf = Vec::with_capacity(8 << 20);
        let mut chunk = [0u8; 65536];
        loop {
            let n = out.read(&mut chunk).map_err(|e| e.to_string())?;
            if n == 0 { return Ok(buf); }
            buf.extend_from_slice(&chunk[..n]);
            if buf.len() > 160 << 20 { return Err("áudio grande demais (mais de 160 MB)".into()); }
        }
    });
    let end = Instant::now() + Duration::from_secs(240);
    while child.try_wait().map_err(|e| e.to_string())?.is_none() {
        if Instant::now() > end || oh.is_finished() {
            if oh.is_finished() && Instant::now() <= end { break; }
            let _ = child.kill();
            let _ = child.wait();
            return Err("demorou demais".into());
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let bytes = oh.join().map_err(|_| "leitura parou".to_string())??;
    let serr = eh.join().unwrap_or_default();
    if !status.success() || bytes.len() < 1024 {
        return Err(serr.lines().filter(|l| l.contains("ERROR")).last().unwrap_or(serr.trim()).chars().take(300).collect::<String>().if_empty("sem áudio"));
    }
    Ok(bytes)
}

trait IfEmpty { fn if_empty(self, d: &str) -> String; }
impl IfEmpty for String { fn if_empty(self, d: &str) -> String { if self.trim().is_empty() { d.to_owned() } else { self } } }

#[tauri::command]
pub async fn dj_bytes(app: AppHandle, id: String) -> Result<tauri::ipc::Response, String> {
    if id.len() != 11 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err("id inválido".into());
    }
    let root = app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("yt-dlp");
    let bytes = tauri::async_runtime::spawn_blocking(move || fetch_retry(&root, &id))
    .await
    .map_err(|e| e.to_string())??;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub async fn dj_audio(app: AppHandle, id: String) -> Result<String, String> {
    if id.len() != 11 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err("id inválido".into());
    }
    let root = app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("yt-dlp");
    tauri::async_runtime::spawn_blocking(move || {
        let exe = ensure(&root, false)?;
        match resolve(&exe, &id) {
            Ok(u) => Ok(u),
            Err(e) if e.contains("Video unavailable") || e.contains("Private video") => Err(e), // o vídeo é que não existe: atualizar não ajuda
            Err(e) => {
                if !may_refresh() {
                    return Err(e);
                }
                match ensure(&root, true) {
                    Ok(new) => resolve(&new, &id),
                    Err(_) => Err(e),
                }
            }
        }
    })
    .await
    .map_err(|e| e.to_string())?
}
