// Som do PC para a tela compartilhada SEM a voz do BAGRENATION (S-1354).
// O som do sistema que o navegador captura leva tudo, inclusive a voz dos amigos que o app está tocando:
// quem assiste se escuta de volta. Aqui o Windows (10 2004+) captura o som de todos os processos
// MENOS a árvore do WebView2 deste app (process loopback, modo EXCLUDE_TARGET_PROCESS_TREE). O WebView2 toca o
// áudio no serviço de áudio dele (msedgewebview2 --utility-sub-type=audio), neto deste exe. Medido no S-1354: o
// Windows NÃO liga esse neto à árvore deste exe (excluindo o próprio app a voz vazava inteira), mas liga à árvore
// do processo principal do WebView2 (filho direto deste exe). Então o alvo é esse filho.
// Sai PCM 16 bits, 48 kHz, estéreo; a página monta a faixa.
// S-2946 (1.9.9): antes cada bloco de 20 ms ia para a página pelo canal do Tauri (1 script + 1 pedido por bloco, 50 de
// cada por segundo, atravessando o processo principal do WebView2): medido, só isso custava ~40% de um núcleo com a tela
// parada. Agora a captura junta o som num único buffer e a PÁGINA puxa (sys_audio_pull) o que juntou, >= 60 ms por vez:
// ~16 pedidos por segundo, sem script, e 1 cópia só (da captura para o buffer).
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::SeqCst};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::core::{implement, Interface, Ref, Result};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, BLOB, COINIT_MULTITHREADED};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
use windows::Win32::System::Threading::{CreateEventW, GetCurrentProcessId, SetEvent, WaitForSingleObject};
use windows::Win32::System::Variant::VT_BLOB;

static GEN: AtomicU32 = AtomicU32::new(0); // cada start/stop troca a geração; a captura antiga para sozinha

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Done(HANDLE);
impl IActivateAudioInterfaceCompletionHandler_Impl for Done_Impl {
    fn ActivateCompleted(&self, _op: Ref<'_, IActivateAudioInterfaceAsyncOperation>) -> Result<()> {
        unsafe { SetEvent(self.0) }
    }
}

const RATE: u32 = 48_000;
const MS: usize = (RATE as usize / 1000) * 4; // bytes de 1 ms de estéreo 16 bits
const MIN_PULL: usize = 60 * MS; // a página recebe pelo menos 60 ms por pedido (ou o que houver depois de 250 ms)
const CAP: usize = 400 * MS; // página lenta: guarda no máximo 400 ms e joga fora o mais velho
const IDLE: u64 = 5000; // ninguém puxa há 5 s (página travou/fechou): a captura para sozinha

static PIPE: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static MORE: Condvar = Condvar::new();
static PULLED: AtomicU64 = AtomicU64::new(0); // quando a página puxou pela última vez (ms desde o início do app)
fn now_ms() -> u64 {
    static T0: OnceLock<Instant> = OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Processo principal do WebView2 deste app (msedgewebview2.exe filho direto deste exe).
unsafe fn webview_pid() -> Option<u32> {
    let me = GetCurrentProcessId();
    let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
    let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut found = None;
    let mut more = Process32FirstW(snap, &mut e).is_ok();
    while more {
        let name = String::from_utf16_lossy(&e.szExeFile[..e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len())]);
        if e.th32ParentProcessID == me && name.eq_ignore_ascii_case("msedgewebview2.exe") {
            found = Some(e.th32ProcessID);
            break;
        }
        more = Process32NextW(snap, &mut e).is_ok();
    }
    let _ = CloseHandle(snap);
    found
}

unsafe fn open() -> Result<(IAudioClient, IAudioCaptureClient, HANDLE)> {
    let target = webview_pid().ok_or_else(|| windows::core::Error::new(windows::core::HRESULT(0x8000_4005u32 as i32), "processo do WebView2 não encontrado"))?;
    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: target,
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };
    // ManuallyDrop: o Drop do PROPVARIANT do windows-rs chama PropVariantClear, que liberaria o blob (está na pilha)
    let prop = std::mem::ManuallyDrop::new(PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_BLOB,
                Anonymous: PROPVARIANT_0_0_0 {
                    blob: BLOB { cbSize: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32, pBlobData: &mut params as *mut _ as *mut u8 },
                },
                ..Default::default()
            }),
        },
    });
    let done = CreateEventW(None, false, false, None)?;
    let handler: IActivateAudioInterfaceCompletionHandler = Done(done).into();
    let op = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&*prop), &handler)?;
    let waited = WaitForSingleObject(done, 5000);
    let _ = CloseHandle(done);
    if waited != WAIT_OBJECT_0 {
        return Err(windows::core::Error::new(windows::core::HRESULT(0x8000_000Au32 as i32), "ativação do áudio demorou"));
    }
    let mut hr = windows::core::HRESULT(0);
    let mut iface = None;
    op.GetActivateResult(&mut hr, &mut iface)?;
    hr.ok()?;
    let client: IAudioClient = iface.unwrap().cast()?;
    // process loopback não tem GetMixFormat: pede o formato e o Windows converte
    let fmt = WAVEFORMATEX { wFormatTag: WAVE_FORMAT_PCM as u16, nChannels: 2, nSamplesPerSec: RATE, nAvgBytesPerSec: RATE * 4, nBlockAlign: 4, wBitsPerSample: 16, cbSize: 0 };
    client.Initialize(
        AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
        200_000, // 20 ms (unidade de 100 ns)
        0,
        &fmt,
        None,
    )?;
    let ev = CreateEventW(None, false, false, None)?;
    client.SetEventHandle(ev)?;
    let cap: IAudioCaptureClient = client.GetService()?;
    Ok((client, cap, ev))
}

fn run(gen: u32, ready: std::sync::mpsc::Sender<std::result::Result<(), String>>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let (client, cap, ev) = match open().and_then(|o| o.0.Start().map(|_| o)) {
            Ok(o) => o,
            Err(e) => { let _ = ready.send(Err(e.to_string())); CoUninitialize(); return; }
        };
        PIPE.lock().unwrap_or_else(|e| e.into_inner()).clear();
        PULLED.store(now_ms(), SeqCst);
        let _ = ready.send(Ok(()));
        'outer: while GEN.load(SeqCst) == gen {
            WaitForSingleObject(ev, 100); // sem nada tocando o Windows não manda pacote: a página completa com silêncio
            if now_ms().saturating_sub(PULLED.load(SeqCst)) > IDLE {
                let _ = GEN.compare_exchange(gen, gen + 1, SeqCst, SeqCst);
                break;
            }
            let mut pipe = PIPE.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                match cap.GetNextPacketSize() { Ok(0) => break, Ok(_) => {}, Err(_) => break 'outer }
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                if cap.GetBuffer(&mut data, &mut frames, &mut flags, None, None).is_err() { break 'outer; }
                let n = frames as usize * 4;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    let len = pipe.len();
                    pipe.resize(len + n, 0);
                } else {
                    pipe.extend_from_slice(std::slice::from_raw_parts(data, n));
                }
                let _ = cap.ReleaseBuffer(frames);
            }
            if pipe.len() > CAP {
                let cut = (pipe.len() - CAP) & !3; // sempre amostras inteiras (4 bytes)
                pipe.drain(..cut);
            }
            let enough = pipe.len() >= MIN_PULL;
            drop(pipe);
            if enough { MORE.notify_all(); }
        }
        let _ = client.Stop();
        let _ = CloseHandle(ev);
        CoUninitialize();
        PIPE.lock().unwrap_or_else(|e| e.into_inner()).clear();
        MORE.notify_all();
    }
}

/// Liga a captura do som do PC (sem o BAGRENATION). Responde só depois de abrir, para a página saber se deu.
/// Devolve o número desta captura: a página passa esse número em cada sys_audio_pull.
#[tauri::command]
pub async fn sys_audio_start() -> std::result::Result<u32, String> {
    let gen = GEN.fetch_add(1, SeqCst) + 1;
    MORE.notify_all();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || run(gen, tx));
    rx.recv().map_err(|e| e.to_string())??;
    Ok(gen)
}

/// A página chama em laço: espera juntar >= 60 ms de som (no máximo 250 ms; sem som tocando volta vazio) e devolve
/// os bytes crus. Erro "fim" = esta captura acabou (parou ou outra começou).
#[tauri::command]
pub async fn sys_audio_pull(gen: u32) -> std::result::Result<tauri::ipc::Response, String> {
    tauri::async_runtime::spawn_blocking(move || {
        PULLED.store(now_ms(), SeqCst);
        let end = Instant::now() + Duration::from_millis(250);
        let mut pipe = PIPE.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if GEN.load(SeqCst) != gen { return Err("fim".to_string()); }
            if pipe.len() >= MIN_PULL { break; }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() { break; }
            pipe = MORE.wait_timeout(pipe, left.min(Duration::from_millis(50))).unwrap_or_else(|e| e.into_inner()).0;
        }
        PULLED.store(now_ms(), SeqCst);
        Ok(tauri::ipc::Response::new(std::mem::take(&mut *pipe)))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn sys_audio_stop() {
    GEN.fetch_add(1, SeqCst);
    MORE.notify_all();
}
