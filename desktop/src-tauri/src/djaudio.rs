// Bagre DJ no app (S-1580; streaming desde o S-2946, 1.9.9): acha o endereço direto do áudio de um vídeo com o yt-dlp
// (sem baixar a música) e repassa o áudio em pedaços, do YouTube para o <audio> da página, pelo protocolo "djstream".
// Nada de música é gravado em disco nem guardado inteiro na memória; o servidor do chat nunca vê o áudio. O yt-dlp não vem junto do app: no 1º uso o app baixa a release oficial
// (github.com/yt-dlp/yt-dlp, yt-dlp_win.zip, a versão em pasta, que abre bem mais rápido que o .exe único) para a
// pasta de dados do app, confere o SHA-256 contra o SHA2-256SUMS da mesma release e extrai com o tar.exe do Windows.
// Se falhar (o YouTube mudou), tenta de novo e baixa a release mais nova (no máximo a cada 30 min; S-2943); se ainda falhar, a página
// pula a música. O endereço é preso ao IP deste PC: cada um resolve o seu; o servidor só guarda o id do vídeo.
use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use tauri::http::{header, Method, Request, Response, StatusCode};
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

// ---------- S-2946 (1.9.9): streaming ----------
// Antes (1.9.6 a 1.9.8) o yt-dlp baixava o áudio INTEIRO para a memória antes do primeiro som (dj_bytes): música longa
// demorava e travava. Agora o yt-dlp só resolve o endereço direto (igual ao `yt-dlp -g`) e o app repassa o áudio
// do YouTube em pedaços pequenos (pedido por faixa de bytes), conforme o <audio> pede: o som começa no 1º pedaço.
// O repasse existe porque o servidor do YouTube não manda CORS e, sem CORS, o som não entra no Web Audio (a trilha que
// vai para a call). O endereço é preso ao IP deste PC e vence em horas: fica guardado 3 h só na memória.
#[derive(Clone)]
struct Src { url: String, len: u64, mime: &'static str, at: Instant }
static SRCS: Mutex<Option<HashMap<String, Src>>> = Mutex::new(None);
static GATES: Mutex<Option<HashMap<String, Arc<Mutex<()>>>>> = Mutex::new(None);
const SRC_TTL: Duration = Duration::from_secs(3 * 3600);
const FIRST: u64 = 192 * 1024; // 1º pedaço pequeno (~10 s de música): o som sai logo
const NEXT: u64 = 512 * 1024; // os seguintes (~25 s cada); o <audio> pede o próximo quando o buffer dele baixa
static SERVED: AtomicU64 = AtomicU64::new(0); // bytes de áudio repassados (prova do streaming no teste)
static REQS: AtomicU64 = AtomicU64::new(0);
static RESOLVED: AtomicU64 = AtomicU64::new(0);

fn valid(id: &str) -> bool { id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') }

fn cached(id: &str) -> Option<Src> {
    let g = SRCS.lock().unwrap_or_else(|e| e.into_inner());
    g.as_ref().and_then(|m| m.get(id)).filter(|s| s.at.elapsed() < SRC_TTL).cloned()
}
fn forget(id: &str) { if let Some(m) = SRCS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() { m.remove(id); } }
fn remember(id: &str, s: &Src) {
    let mut g = SRCS.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(HashMap::new);
    if m.len() > 200 { m.retain(|_, v| v.at.elapsed() < SRC_TTL / 3); }
    m.insert(id.to_owned(), s.clone());
}

fn resolve(exe: &Path, id: &str, root: &Path) -> Result<Src, String> {
    // só resolve (o -O não baixa nada): endereço | tamanho | extensão. O cache do yt-dlp (só dados do player, nunca música)
    // fica na pasta do app.
    let out = run(Command::new(exe).args(["-f", "bestaudio[ext=webm]/bestaudio", "--no-playlist", "--no-warnings", "--no-progress",
        "-O", "%(url)s|%(filesize,filesize_approx)s|%(ext)s", "--cache-dir"]).arg(root.join("cache")).arg("--")
        .arg(format!("https://www.youtube.com/watch?v={id}")), 40)?;
    let line = out.lines().find(|l| l.starts_with("https://")).ok_or("sem endereço de áudio")?;
    let mut p = line.rsplitn(3, '|');
    let ext = p.next().unwrap_or("").trim().to_ascii_lowercase();
    let len = p.next().and_then(|s| s.trim().parse::<f64>().ok()).map_or(0, |v| v as u64);
    let url = p.next().ok_or("sem endereço de áudio")?.to_owned();
    let mime = match ext.as_str() { "m4a" | "mp4" => "audio/mp4", "mp3" => "audio/mpeg", "ogg" | "opus" => "audio/ogg", _ => "audio/webm" };
    RESOLVED.fetch_add(1, Relaxed);
    Ok(Src { url, len, mime, at: Instant::now() })
}

/// Endereço direto do áudio, guardado 3 h. Erro passageiro: até 3 tentativas (pausa de 2 s e 5 s) e, se ainda falhar,
/// atualiza o yt-dlp (no máximo a cada 30 min) e tenta mais 1. Dois pedidos da mesma música resolvem uma vez só.
fn prepare(root: &Path, id: &str, fresh: bool) -> Result<Src, String> {
    if !fresh { if let Some(s) = cached(id) { return Ok(s); } }
    let gate = {
        let mut g = GATES.lock().unwrap_or_else(|e| e.into_inner());
        let m = g.get_or_insert_with(HashMap::new);
        if m.len() > 64 { m.retain(|_, v| Arc::strong_count(v) > 1); }
        m.entry(id.to_owned()).or_default().clone()
    };
    let _one = gate.lock().unwrap_or_else(|e| e.into_inner());
    if !fresh { if let Some(s) = cached(id) { return Ok(s); } }
    let exe = exe_now(root)?;
    let mut last = String::new();
    for (i, wait) in [0u64, 2, 5].iter().enumerate() {
        if i > 0 { std::thread::sleep(Duration::from_secs(*wait)); }
        match resolve(&exe, id, root) {
            Ok(s) => { remember(id, &s); return Ok(s); }
            Err(e) if !transient(&e) => return Err(e),
            Err(e) => last = e,
        }
    }
    if may_refresh() {
        if let Ok(new) = ensure(root, true) {
            let s = resolve(&new, id, root)?;
            remember(id, &s);
            return Ok(s);
        }
    }
    Err(last)
}

fn root_of(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("yt-dlp"))
}

/// A página chama antes de tocar (e para a próxima da fila): resolve o endereço e devolve o erro do yt-dlp se houver.
#[tauri::command]
pub async fn dj_prepare(app: AppHandle, id: String, fresh: Option<bool>) -> Result<(), String> {
    if !valid(&id) { return Err("id inválido".into()); }
    let root = root_of(&app)?;
    tauri::async_runtime::spawn_blocking(move || prepare(&root, &id, fresh == Some(true)).map(|_| ()))
        .await
        .map_err(|e| e.to_string())?
}

/// Números do streaming (teste e diagnóstico): bytes repassados, pedidos e endereços resolvidos desde que o app abriu.
#[tauri::command]
pub fn dj_stats() -> serde_json::Value {
    let n = SRCS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map_or(0, |m| m.len());
    serde_json::json!({ "served": SERVED.load(Relaxed), "reqs": REQS.load(Relaxed), "resolved": RESOLVED.load(Relaxed), "cached": n })
}

fn client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        // o reqwest do app vem sem provedor de criptografia embutido (o mesmo do atualizador): instala o ring se faltar
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            let _ = rustls::crypto::ring::default_provider().install_default();
        }
        reqwest::Client::builder().connect_timeout(Duration::from_secs(10)).timeout(Duration::from_secs(30)).build().expect("cliente HTTP")
    })
}

fn plain(status: StatusCode, msg: &str) -> Response<Vec<u8>> {
    Response::builder().status(status)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .body(msg.as_bytes().to_vec()).unwrap()
}

fn parse_range(v: &str) -> Option<(u64, Option<u64>)> { // "bytes=INICIO-[FIM]"
    let r = v.trim().strip_prefix("bytes=")?;
    let (a, b) = r.split(',').next()?.trim().split_once('-')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()))
}

/// Protocolo "djstream" (https://djstream.localhost/<id do vídeo>): devolve UM pedaço do áudio (206), buscado na hora no
/// YouTube com o mesmo intervalo de bytes. Nada é gravado: o pedaço vai da rede para o <audio>.
pub async fn serve(app: AppHandle, req: Request<Vec<u8>>) -> Response<Vec<u8>> {
    if req.method() == Method::OPTIONS {
        return Response::builder().status(StatusCode::NO_CONTENT)
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*").header(header::ACCESS_CONTROL_ALLOW_HEADERS, "Range")
            .body(Vec::new()).unwrap();
    }
    let id = req.uri().path().trim_matches('/').to_owned();
    if !valid(&id) { return plain(StatusCode::BAD_REQUEST, "id inválido"); }
    let (start, want_end) = req.headers().get(header::RANGE).and_then(|v| v.to_str().ok()).and_then(parse_range).unwrap_or((0, None));
    let root = match root_of(&app) { Ok(r) => r, Err(e) => return plain(StatusCode::INTERNAL_SERVER_ERROR, &e) };
    for attempt in 0..2 {
        let (r2, i2) = (root.clone(), id.clone());
        let src = match tauri::async_runtime::spawn_blocking(move || prepare(&r2, &i2, attempt > 0)).await {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => return plain(StatusCode::BAD_GATEWAY, &e),
            Err(e) => return plain(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
        };
        let mut end = start + if start == 0 { FIRST } else { NEXT } - 1;
        if let Some(e) = want_end { end = end.min(e); }
        if src.len > 0 {
            if start >= src.len {
                return Response::builder().status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*").header(header::CONTENT_RANGE, format!("bytes */{}", src.len))
                    .body(Vec::new()).unwrap();
            }
            end = end.min(src.len - 1);
        }
        let up = match client().get(&src.url).header(header::RANGE, format!("bytes={start}-{end}")).send().await {
            Ok(r) => r,
            Err(e) => return plain(StatusCode::BAD_GATEWAY, &format!("sem resposta do YouTube: {e}")),
        };
        let st = up.status();
        if st == StatusCode::PARTIAL_CONTENT || (st == StatusCode::OK && start == 0) {
            let mut total = up.headers().get(header::CONTENT_RANGE).and_then(|v| v.to_str().ok())
                .and_then(|s| s.rsplit('/').next()).and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(src.len);
            let body = match up.bytes().await { Ok(b) => b.to_vec(), Err(e) => return plain(StatusCode::BAD_GATEWAY, &format!("o áudio parou no meio: {e}")) };
            if body.is_empty() { return plain(StatusCode::BAD_GATEWAY, "pedaço vazio"); }
            if st == StatusCode::OK { total = body.len() as u64; } // o servidor mandou tudo de uma vez (arquivo pequeno)
            let last = start + body.len() as u64 - 1;
            SERVED.fetch_add(body.len() as u64, Relaxed);
            REQS.fetch_add(1, Relaxed);
            return Response::builder().status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_TYPE, src.mime)
                .header(header::CONTENT_RANGE, if total > 0 { format!("bytes {start}-{last}/{total}") } else { format!("bytes {start}-{last}/*") })
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::CONTENT_LENGTH, body.len())
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, "Content-Range, Accept-Ranges, Content-Length")
                .header(header::CACHE_CONTROL, "no-store")
                .body(body).unwrap();
        }
        if attempt == 0 && matches!(st.as_u16(), 403 | 404 | 410) { forget(&id); continue; } // o endereço venceu: resolve de novo
        return plain(StatusCode::BAD_GATEWAY, &format!("o YouTube respondeu {st}"));
    }
    plain(StatusCode::BAD_GATEWAY, "sem áudio")
}

/// E2 do S-2946: nenhuma música fica em disco. As versões anteriores também não gravavam (o yt-dlp mandava o áudio para
/// a memória), mas a limpeza garante: apaga qualquer arquivo de áudio/vídeo ou download pela metade na pasta de dados do app.
pub fn purge_music(app: &AppHandle) -> u32 {
    let Ok(base) = app.path().app_local_data_dir() else { return 0 };
    let mut n = 0;
    for dir in [base.clone(), base.join("yt-dlp")] {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for f in rd.flatten() {
            let p = f.path();
            if !p.is_file() { continue; }
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            if matches!(ext.as_str(), "webm" | "m4a" | "mp3" | "mp4" | "mkv" | "opus" | "ogg" | "wav" | "aac" | "flac" | "part" | "ytdl")
                && std::fs::remove_file(&p).is_ok() { n += 1; }
        }
    }
    n
}
