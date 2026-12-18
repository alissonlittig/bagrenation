// S-3054 (2.1.0): a tela sai do navegador. Até a 2.0 o app capturava a tela pelo WebView2 (getDisplayMedia, o mesmo
// caminho do Google Meet) e codificava na página (WebCodecs); só ler os quadros da captura já custava ~100% de um núcleo.
// Agora o próprio app faz tudo na placa de vídeo, sem passar pela página:
//   Windows Graphics Capture (tela ou janela, com cursor) -> textura na placa -> Video Processor (BGRA -> NV12 e escala,
//   na placa) -> codificador H.264 de hardware do Windows (Media Foundation: Intel QuickSync, NVIDIA NVENC, AMD AMF)
//   -> quadros prontos (Annex-B) numa fila. A página PUXA a fila (nat_pull, igual ao som do PC em sysaudio.rs) e manda os
//   MESMOS bytes a todos pela transmissão única da 2.0 (canal de dados). Quem assiste não muda nada.
// Sem codificador de hardware: nat_start devolve erro e a página volta ao caminho da 2.0 (reserva em software).
// S-3064 (2.1.2): a moldura AMARELA que o Windows desenha em volta do que está sendo capturado.
//   Windows 11 e Windows 10 20348+: a captura acima pede "sem moldura" (GraphicsCaptureAccess Borderless +
//   IsBorderRequired=false). Windows 10 comum (19041-19045) não tem como tirar a moldura dessa captura, então a TELA
//   INTEIRA vem pela Duplicação da Área de Trabalho (DXGI Desktop Duplication: sem moldura, também na placa; o cursor é
//   desenhado por nós) e segue o mesmo conversor e codificador. JANELA no Windows 10 continua pela captura de antes
//   (com moldura): recortar a janela da tela mostraria o que estiver por cima dela (conversa, outro programa).
//   Decisão na hora, pela API presente no Windows (não pelo número da versão). BAGRE_NATCAP=dxgi|wgc força um dos dois.
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::core::{Interface, GUID};
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureAccess, GraphicsCaptureAccessKind, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Foundation::Metadata::ApiInformation;
use windows::core::HSTRING;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput1, IDXGIOutput5, IDXGIOutputDuplication, IDXGIResource, IDXGISurface1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTPUT_DESC};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Gdi::{DeleteObject, HGDIOBJ};
use windows::Win32::UI::WindowsAndMessaging::{DrawIconEx, GetCursorInfo, GetIconInfo, CURSORINFO, CURSOR_SHOWING, DI_NORMAL, HICON, ICONINFO};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::core::BOOL;
use windows::Win32::Foundation::{HANDLE, HMODULE, HWND, LPARAM, RECT, TRUE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{CreateEventW, GetCurrentProcessId, SetEvent, WaitForSingleObject};
use windows::Win32::System::Variant::{VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_BOOL, VT_UI4};
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowLongW, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, GWL_EXSTYLE, WS_EX_TOOLWINDOW};

type R<T> = windows::core::Result<T>;
fn fail(msg: &str) -> windows::core::Error { windows::core::Error::new(windows::core::HRESULT(0x8000_4005u32 as i32), msg) }

// ---------- estado dividido com a página ----------
static GEN: AtomicU32 = AtomicU32::new(0); // cada start/stop troca a geração; a captura antiga para sozinha
static END_WHY: Mutex<String> = Mutex::new(String::new()); // S-3121: por que a captura acabou sozinha (vai junto do "fim" para a página)
static PULLED: AtomicU64 = AtomicU64::new(0); // última vez que a página puxou (ms)
static LIVE: AtomicU64 = AtomicU64::new(0); // última vez que puxou COM alguém assistindo (só aí a placa codifica tudo)
static SNAP: AtomicBool = AtomicBool::new(false); // ninguém assistindo: 1 quadro inteiro só, para a prévia de quem compartilha
static KEY: AtomicBool = AtomicBool::new(true); // alguém precisa de um quadro inteiro
static WANT_H: AtomicU32 = AtomicU32::new(1080); // altura máxima (0 = a da fonte)
static WANT_FPS: AtomicU32 = AtomicU32::new(60);
static WANT_BPS: AtomicU32 = AtomicU32::new(8_000_000);
static ARR: AtomicU64 = AtomicU64::new(0); // quadros que o Windows entregou (medida)
static T_COPY: AtomicU64 = AtomicU64::new(0); // µs gastos pegando/copiando quadros (medida)
static T_ENC: AtomicU64 = AtomicU64::new(0); // µs gastos convertendo/entregando ao codificador (medida)
const IDLE_ENC: u64 = 1500; // a página não puxa há 1,5 s: ninguém assiste pelo método novo, a placa para de codificar
const IDLE_END: u64 = 20_000; // a página sumiu há 20 s: a captura acaba sozinha
const PIPE_CAP: usize = 6 << 20; // página atrasada: passou disso, joga fora e recomeça num quadro inteiro

struct Pipe { data: Vec<u8>, cfg: String, cfg_sent: bool, seq: u32, stats: String }
static PIPE: Mutex<Pipe> = Mutex::new(Pipe { data: Vec::new(), cfg: String::new(), cfg_sent: false, seq: 0, stats: String::new() });
static MORE: Condvar = Condvar::new();
fn now_ms() -> u64 {
    static T0: OnceLock<Instant> = OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn var_u32(v: u32) -> VARIANT {
    VARIANT { Anonymous: VARIANT_0 { Anonymous: ManuallyDrop::new(VARIANT_0_0 { vt: VT_UI4, wReserved1: 0, wReserved2: 0, wReserved3: 0, Anonymous: VARIANT_0_0_0 { ulVal: v } }) } }
}
fn var_bool(v: bool) -> VARIANT {
    VARIANT { Anonymous: VARIANT_0 { Anonymous: ManuallyDrop::new(VARIANT_0_0 { vt: VT_BOOL, wReserved1: 0, wReserved2: 0, wReserved3: 0, Anonymous: VARIANT_0_0_0 { boolVal: windows::Win32::Foundation::VARIANT_BOOL(if v { -1 } else { 0 }) } }) } }
}

// ---------- fontes (telas e janelas) ----------
unsafe extern "system" fn mon_cb(m: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
    let v = &mut *(l.0 as *mut Vec<HMONITOR>);
    v.push(m);
    TRUE
}
fn monitors() -> Vec<HMONITOR> {
    let mut v: Vec<HMONITOR> = Vec::new();
    unsafe { let _ = EnumDisplayMonitors(None, None, Some(mon_cb), LPARAM(&mut v as *mut _ as isize)); }
    v
}
unsafe extern "system" fn win_cb(h: HWND, l: LPARAM) -> BOOL {
    let v = &mut *(l.0 as *mut Vec<(isize, String)>);
    if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() { return TRUE; }
    if GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 { return TRUE; }
    let mut pid = 0u32;
    GetWindowThreadProcessId(h, Some(&mut pid));
    if pid == GetCurrentProcessId() { return TRUE; } // a própria janela do BAGRENATION (espelho infinito)
    let n = GetWindowTextLengthW(h);
    if n <= 0 { return TRUE; }
    let mut buf = vec![0u16; n as usize + 1];
    let got = GetWindowTextW(h, &mut buf);
    let t = String::from_utf16_lossy(&buf[..got.max(0) as usize]);
    if t.trim().is_empty() || t == "Program Manager" { return TRUE; }
    v.push((h.0 as isize, t));
    TRUE
}

/// Lista o que dá para compartilhar: telas (na ordem do Windows) e janelas abertas.
#[tauri::command]
pub fn nat_sources() -> serde_json::Value {
    let mut out = Vec::new();
    for (i, m) in monitors().iter().enumerate() {
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe { let _ = GetMonitorInfoW(*m, &mut mi); }
        let r = mi.rcMonitor;
        out.push(serde_json::json!({ "kind": "monitor", "id": i, "name": format!("Tela {}", i + 1), "w": r.right - r.left, "h": r.bottom - r.top, "main": mi.dwFlags & 1 != 0 }));
    }
    let mut w: Vec<(isize, String)> = Vec::new();
    unsafe { let _ = EnumWindows(Some(win_cb), LPARAM(&mut w as *mut _ as isize)); }
    for (h, t) in w { out.push(serde_json::json!({ "kind": "window", "id": h, "name": t })); }
    serde_json::Value::Array(out)
}

// ---------- placa: dispositivo, captura, conversão ----------
struct Gpu { dev: ID3D11Device, ctx: ID3D11DeviceContext, vdev: ID3D11VideoDevice, vctx: ID3D11VideoContext, rt: IDirect3DDevice }
unsafe fn gpu(ad: Option<&IDXGIAdapter1>) -> R<Gpu> {
    let mut dev = None;
    let mut ctx = None;
    let fl = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
    match ad { // a duplicação exige o dispositivo na placa que liga a tela (notebook com 2 placas)
        Some(a) => D3D11CreateDevice(&a.cast::<IDXGIAdapter>()?, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), fl, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx))?,
        None => D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), fl, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx))?,
    }
    let dev: ID3D11Device = dev.ok_or_else(|| fail("sem placa"))?;
    let ctx: ID3D11DeviceContext = ctx.ok_or_else(|| fail("sem contexto"))?;
    if let Ok(mt) = dev.cast::<ID3D11Multithread>() { let _ = mt.SetMultithreadProtected(true); } // o codificador usa o mesmo dispositivo em outra thread
    let rt: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dev.cast::<IDXGIDevice>()?)?.cast()?;
    Ok(Gpu { vdev: dev.cast()?, vctx: ctx.cast()?, dev, ctx, rt })
}

fn tex(g: &Gpu, w: u32, h: u32, fmt: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT, bind: u32) -> R<ID3D11Texture2D> { tex_m(g, w, h, fmt, bind, 0) }
fn tex_m(g: &Gpu, w: u32, h: u32, fmt: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT, bind: u32, misc: u32) -> R<ID3D11Texture2D> {
    let d = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: fmt, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: bind, CPUAccessFlags: 0, MiscFlags: misc };
    let mut t = None;
    unsafe { g.dev.CreateTexture2D(&d, None, Some(&mut t))?; }
    t.ok_or_else(|| fail("textura"))
}

const POOL: i32 = 3; // S-3056: buffers da captura (com 2 o Windows entregava menos quadros com a placa ocupada)
const RING: usize = 4; // quadros NV12 em rodízio: o codificador lê um enquanto o próximo é convertido
struct Conv { src: ID3D11Texture2D, vp: ID3D11VideoProcessor, inv: ID3D11VideoProcessorInputView, outs: Vec<(ID3D11Texture2D, ID3D11VideoProcessorOutputView)>, at: usize }
unsafe fn conv(g: &Gpu, sw: u32, sh: u32, ow: u32, oh: u32, fps: u32, gdi: bool) -> R<Conv> {
    // gdi: a duplicação não traz o cursor; ele é desenhado nesta textura pelo GDI (DrawIconEx)
    let misc = if gdi { D3D11_RESOURCE_MISC_GDI_COMPATIBLE.0 as u32 } else { 0 };
    let src = tex_m(g, sw, sh, DXGI_FORMAT_B8G8R8A8_UNORM, (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32, misc)?;
    let rate = DXGI_RATIONAL { Numerator: fps, Denominator: 1 };
    let cd = D3D11_VIDEO_PROCESSOR_CONTENT_DESC { InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, InputFrameRate: rate, InputWidth: sw, InputHeight: sh, OutputFrameRate: rate, OutputWidth: ow, OutputHeight: oh, Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED };
    let en = g.vdev.CreateVideoProcessorEnumerator(&cd)?;
    let vp = g.vdev.CreateVideoProcessor(&en, 0)?;
    let mut ivd = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC { FourCC: 0, ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D, ..Default::default() };
    ivd.Anonymous.Texture2D = D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: 0 };
    let mut inv = None;
    g.vdev.CreateVideoProcessorInputView(&src, &en, &ivd, Some(&mut inv))?;
    let mut outs = Vec::new();
    for _ in 0..RING {
        let t = tex(g, ow, oh, DXGI_FORMAT_NV12, D3D11_BIND_RENDER_TARGET.0 as u32)?;
        let mut ovd = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC { ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D, ..Default::default() };
        ovd.Anonymous.Texture2D = D3D11_TEX2D_VPOV { MipSlice: 0 };
        let mut ov = None;
        g.vdev.CreateVideoProcessorOutputView(&t, &en, &ovd, Some(&mut ov))?;
        outs.push((t, ov.ok_or_else(|| fail("saída do conversor"))?));
    }
    // entrada: RGB 0-255; saída: YCbCr BT.709 16-235 (o mesmo que o codificador anuncia no fluxo)
    g.vctx.VideoProcessorSetStreamColorSpace(&vp, 0, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 });
    g.vctx.VideoProcessorSetOutputColorSpace(&vp, &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: (1 << 2) | (1 << 4) });
    g.vctx.VideoProcessorSetStreamAutoProcessingMode(&vp, 0, false);
    g.vctx.VideoProcessorSetStreamFrameFormat(&vp, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
    Ok(Conv { src, vp, inv: inv.ok_or_else(|| fail("entrada do conversor"))?, outs, at: 0 })
}
unsafe fn blt(g: &Gpu, c: &mut Conv) -> R<ID3D11Texture2D> {
    c.at = (c.at + 1) % RING;
    let (t, ov) = &c.outs[c.at];
    let st = D3D11_VIDEO_PROCESSOR_STREAM { Enable: TRUE, pInputSurface: ManuallyDrop::new(Some(c.inv.clone())), ..Default::default() };
    let r = g.vctx.VideoProcessorBlt(&c.vp, ov, 0, std::slice::from_ref(&st));
    drop(ManuallyDrop::into_inner(st.pInputSurface));
    r?;
    Ok(t.clone())
}

// ---------- codificador H.264 de hardware (Media Foundation, assíncrono) ----------
struct EncShared { need: Mutex<u32>, mft: IMFTransform, out_id: u32, in_id: u32, seq_hdr: Mutex<Vec<u8>>, w: u32, h: u32, alive: AtomicBool }
unsafe impl Send for EncShared {}
unsafe impl Sync for EncShared {}
struct Enc { s: Arc<EncShared>, codec: ICodecAPI, name: String, events: Option<std::thread::JoinHandle<()>>, bps: u32 }

unsafe fn set_size(t: &IMFMediaType, key: &GUID, a: u32, b: u32) -> R<()> { t.SetUINT64(key, ((a as u64) << 32) | b as u64) }

unsafe fn enc_open(g: &Gpu, w: u32, h: u32, fps: u32, bps: u32) -> R<Enc> {
    let out_info = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_H264 };
    let mut acts: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut n = 0u32;
    MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER, None, Some(&out_info), &mut acts, &mut n)?;
    let list: Vec<IMFActivate> = (0..n as usize).filter_map(|i| (*acts.add(i)).take()).collect();
    if !acts.is_null() { CoTaskMemFree(Some(acts as *const _)); }
    if list.is_empty() { return Err(fail("sem codificador H.264 na placa")); }
    let mut last = fail("codificador da placa recusou");
    for a in &list {
        match enc_try(g, a, w, h, fps, bps) { Ok(e) => return Ok(e), Err(e) => { last = e; let _ = a.ShutdownObject(); } }
    }
    Err(last)
}

unsafe fn enc_try(g: &Gpu, a: &IMFActivate, w: u32, h: u32, fps: u32, bps: u32) -> R<Enc> {
    let name = {
        let mut p = windows::core::PWSTR::null();
        let mut l = 0u32;
        if a.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut p, &mut l).is_ok() && !p.is_null() { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as *const _)); s } else { String::from("?") }
    };
    let mft: IMFTransform = a.ActivateObject()?;
    let attrs = mft.GetAttributes()?;
    attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
    let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
    let (mut in_id, mut out_id) = (0u32, 0u32);
    let _ = mft.GetStreamIDs(std::slice::from_mut(&mut in_id), std::slice::from_mut(&mut out_id)); // E_NOTIMPL = 0 e 0
    // o codificador usa o MESMO dispositivo da captura: o quadro não sai da placa
    let mut token = 0u32;
    let mut mgr = None;
    MFCreateDXGIDeviceManager(&mut token, &mut mgr)?;
    let mgr: IMFDXGIDeviceManager = mgr.ok_or_else(|| fail("gerente da placa"))?;
    mgr.ResetDevice(&g.dev, token)?;
    mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, mgr.as_raw() as usize)?;
    let codec: ICodecAPI = mft.cast()?;
    let _ = codec.SetValue(&CODECAPI_AVEncCommonRateControlMode, &var_u32(eAVEncCommonRateControlMode_CBR.0 as u32));
    let _ = codec.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &var_u32(bps));
    let _ = codec.SetValue(&CODECAPI_AVLowLatencyMode, &var_bool(true));
    let _ = codec.SetValue(&CODECAPI_AVEncMPVDefaultBPictureCount, &var_u32(0));
    let _ = codec.SetValue(&CODECAPI_AVEncMPVGOPSize, &var_u32(fps * 4)); // quadro inteiro a cada 4 s (e na hora, quando alguém entra)
    // saída ANTES da entrada (regra do Media Foundation para codificadores)
    let o = MFCreateMediaType()?;
    o.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    o.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
    o.SetUINT32(&MF_MT_AVG_BITRATE, bps)?;
    set_size(&o, &MF_MT_FRAME_SIZE, w, h)?;
    set_size(&o, &MF_MT_FRAME_RATE, fps, 1)?;
    set_size(&o, &MF_MT_PIXEL_ASPECT_RATIO, 1, 1)?;
    o.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
    o.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
    let _ = o.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32);
    let _ = o.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);
    mft.SetOutputType(out_id, &o, 0)?;
    let i = MFCreateMediaType()?;
    i.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    i.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
    set_size(&i, &MF_MT_FRAME_SIZE, w, h)?;
    set_size(&i, &MF_MT_FRAME_RATE, fps, 1)?;
    set_size(&i, &MF_MT_PIXEL_ASPECT_RATIO, 1, 1)?;
    i.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
    let _ = i.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32);
    let _ = i.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);
    mft.SetInputType(in_id, &i, 0)?;
    let mut hdr = Vec::new();
    if let Ok(ot) = mft.GetOutputCurrentType(out_id) {
        if let Ok(n) = ot.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER) { hdr = vec![0u8; n as usize]; let _ = ot.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut hdr, None); }
    }
    mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
    mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
    let s = Arc::new(EncShared { need: Mutex::new(0), mft: mft.clone(), out_id, in_id, seq_hdr: Mutex::new(hdr), w, h, alive: AtomicBool::new(true) });
    let gen_ev: IMFMediaEventGenerator = mft.cast()?;
    let s2 = s.clone();
    let gen_ptr = gen_ev.into_raw() as usize;
    let events = std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let gen_ev = IMFMediaEventGenerator::from_raw(gen_ptr as *mut _);
        event_loop(&s2, &gen_ev);
        drop(gen_ev);
        CoUninitialize();
    });
    Ok(Enc { s, codec, name, events: Some(events), bps })
}

unsafe fn event_loop(s: &EncShared, gen_ev: &IMFMediaEventGenerator) {
    while s.alive.load(SeqCst) {
        let ev = match gen_ev.GetEvent(MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(0)) { Ok(e) => e, Err(_) => break }; // Shutdown acorda com erro
        let t = ev.GetType().unwrap_or(0) as i32;
        if t == METransformNeedInput.0 { *s.need.lock().unwrap_or_else(|e| e.into_inner()) += 1; }
        else if t == METransformHaveOutput.0 { if let Err(e) = take_output(s) { eprintln!("natcap: saída do codificador: {e}"); } }
    }
}

fn nal_types(d: &[u8]) -> (bool, bool, Option<usize>) { // (tem quadro inteiro IDR, tem SPS, posição do SPS)
    let (mut idr, mut sps, mut at) = (false, false, None);
    let mut i = 0;
    while i + 3 < d.len() {
        if d[i] == 0 && d[i + 1] == 0 && d[i + 2] == 1 {
            let t = d[i + 3] & 0x1f;
            if t == 5 { idr = true; }
            if t == 7 { sps = true; at.get_or_insert(i + 3); }
            i += 3;
        } else { i += 1; }
    }
    (idr, sps, at)
}

unsafe fn take_output(s: &EncShared) -> R<()> {
    let info = s.mft.GetOutputStreamInfo(s.out_id)?;
    let provides = info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0 as u32) != 0;
    let mine = if provides { None } else {
        let smp = MFCreateSample()?;
        smp.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max(1 << 20))?)?;
        Some(smp)
    };
    let mut b = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: s.out_id, pSample: ManuallyDrop::new(mine), dwStatus: 0, pEvents: ManuallyDrop::new(None) }];
    let mut st = 0u32;
    let r = s.mft.ProcessOutput(0, &mut b, &mut st);
    let smp = ManuallyDrop::into_inner(std::mem::replace(&mut b[0].pSample, ManuallyDrop::new(None)));
    drop(ManuallyDrop::into_inner(std::mem::replace(&mut b[0].pEvents, ManuallyDrop::new(None))));
    if let Err(e) = r {
        if e.code() == MF_E_TRANSFORM_STREAM_CHANGE { // o codificador mudou a saída: aceita a nova
            let t = s.mft.GetOutputAvailableType(s.out_id, 0)?;
            s.mft.SetOutputType(s.out_id, &t, 0)?;
            return Ok(());
        }
        return Err(e);
    }
    let smp = match smp { Some(x) => x, None => return Ok(()) };
    let buf = smp.ConvertToContiguousBuffer()?;
    let (mut p, mut len) = (std::ptr::null_mut::<u8>(), 0u32);
    buf.Lock(&mut p, None, Some(&mut len))?;
    let data = std::slice::from_raw_parts(p, len as usize).to_vec();
    let _ = buf.Unlock();
    if data.is_empty() { return Ok(()); }
    let ts = smp.GetSampleTime().unwrap_or(0) as f64 / 10.0; // µs
    let (idr, has_sps, _) = nal_types(&data);
    let key = idr || smp.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) == 1;
    let mut frame = Vec::with_capacity(data.len() + 64);
    if key && !has_sps { frame.extend_from_slice(&s.seq_hdr.lock().unwrap_or_else(|e| e.into_inner())); } // SPS/PPS sempre antes do quadro inteiro
    frame.extend_from_slice(&data);
    let codec = if key { nal_types(&frame).2.and_then(|i| frame.get(i + 1..i + 4).map(|b| format!("avc1.{:02X}{:02X}{:02X}", b[0], b[1], b[2]))) } else { None };
    push(frame, key, ts, codec, s.w, s.h);
    Ok(())
}

fn push(frame: Vec<u8>, key: bool, ts: f64, codec: Option<String>, w: u32, h: u32) {
    let mut p = PIPE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = codec {
        let cfg = format!("{{\"c\":\"{c}\",\"w\":{w},\"h\":{h},\"nat\":1}}");
        if cfg != p.cfg { p.cfg = cfg; p.cfg_sent = false; }
    }
    if p.data.len() + frame.len() > PIPE_CAP { p.data.clear(); KEY.store(true, SeqCst); } // página atrasou: recomeça num quadro inteiro
    if p.cfg.is_empty() && !key { return; } // nada antes do 1º quadro inteiro
    p.seq = p.seq.wrapping_add(1);
    let seq = p.seq;
    // mesmo cabeçalho da transmissão única da 2.0 (app.js TXH = 17): [tipo u8][nº u32][tamanho u32][tempo f64], big-endian
    p.data.push(if key { 1 } else { 2 });
    p.data.extend_from_slice(&seq.to_be_bytes());
    p.data.extend_from_slice(&(frame.len() as u32).to_be_bytes());
    p.data.extend_from_slice(&ts.to_be_bytes());
    p.data.extend_from_slice(&frame);
    drop(p);
    MORE.notify_all();
}

impl Enc {
    unsafe fn feed(&self, t: &ID3D11Texture2D, ts100: i64, dur: i64, key: bool) -> R<bool> {
        let mut need = self.s.need.lock().unwrap_or_else(|e| e.into_inner());
        if *need == 0 { return Ok(false); } // a placa ainda está ocupada: este quadro fica para o próximo
        if key { let _ = self.codec.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &var_u32(1)); }
        let mb = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, t, 0, false)?;
        if let Ok(b2) = mb.cast::<IMF2DBuffer>() { if let Ok(l) = b2.GetContiguousLength() { let _ = mb.SetCurrentLength(l); } }
        let smp = MFCreateSample()?;
        smp.AddBuffer(&mb)?;
        smp.SetSampleTime(ts100)?;
        smp.SetSampleDuration(dur)?;
        self.s.mft.ProcessInput(self.s.in_id, &smp, 0)?;
        *need -= 1;
        Ok(true)
    }
    unsafe fn rate(&mut self, bps: u32) {
        if bps.abs_diff(self.bps) * 12 < self.bps { return; } // muda só com diferença de 8% ou mais
        if self.codec.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &var_u32(bps)).is_ok() { self.bps = bps; }
    }
}
impl Drop for Enc {
    fn drop(&mut self) {
        unsafe {
            self.s.alive.store(false, SeqCst);
            let _ = self.s.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            if let Ok(sd) = self.s.mft.cast::<IMFShutdown>() { let _ = sd.Shutdown(); } // acorda a thread de eventos
            if let Some(j) = self.events.take() { let _ = j.join(); }
        }
    }
}

// ---------- o laço da captura ----------
fn even(x: u32) -> u32 { (x.max(2)) & !1 }
fn out_size(sw: u32, sh: u32, maxh: u32) -> (u32, u32) {
    if maxh == 0 || sh <= maxh { return (even(sw), even(sh)); }
    let k = maxh as f64 / sh as f64;
    (even((sw as f64 * k).round() as u32), even(maxh))
}

struct Item(GraphicsCaptureItem);
unsafe fn item_for(kind: &str, id: i64) -> R<Item> {
    let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    let it: GraphicsCaptureItem = if kind == "window" {
        interop.CreateForWindow(HWND(id as *mut _))?
    } else {
        interop.CreateForMonitor(monitor_for(id)?)?
    };
    Ok(Item(it))
}
fn monitor_for(id: i64) -> R<HMONITOR> {
    let m = monitors();
    m.get(id.max(0) as usize).or(m.first()).copied().ok_or_else(|| fail("nenhuma tela"))
}

fn set_stats(s: String) { PIPE.lock().unwrap_or_else(|e| e.into_inner()).stats = s; }

// ---------- S-3064: qual Windows é este (na hora) ----------
/// Número da versão do Windows (19045 = Windows 10 22H2; 22000+ = Windows 11). Só para mostrar nas medidas.
fn win_build() -> u32 {
    use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
    let mut v = OSVERSIONINFOW { dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
    unsafe { let _ = windows::Wdk::System::SystemServices::RtlGetVersion(&mut v); }
    v.dwBuildNumber
}
/// O Windows deixa tirar a moldura amarela da captura? (Windows 11 e Windows 10 20348+; o Windows 10 comum, não)
fn border_api() -> bool {
    static B: OnceLock<bool> = OnceLock::new();
    *B.get_or_init(|| ApiInformation::IsPropertyPresent(&HSTRING::from("Windows.Graphics.Capture.GraphicsCaptureSession"), &HSTRING::from("IsBorderRequired")).unwrap_or(false))
}
/// Pede ao Windows a captura sem moldura (1 vez por abertura do app). "ok" = liberado.
fn borderless() -> String {
    static S: OnceLock<String> = OnceLock::new();
    S.get_or_init(|| {
        if !border_api() { return "sem-api".into(); }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let r = GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless).and_then(|op| op.get());
            let _ = tx.send(r.map(|s| s.0));
            CoUninitialize();
        });
        match rx.recv_timeout(Duration::from_secs(3)) { Ok(Ok(4)) => "ok".into(), Ok(Ok(n)) => format!("negado{n}"), Ok(Err(e)) => format!("erro {:#x}", e.code().0), Err(_) => "sem-resposta".into() }
    }).clone()
}

// ---------- de onde vem a imagem ----------
enum Grab { None, Frame, Resized(SizeInt32) }

/// Windows Graphics Capture (tela ou janela; moldura amarela no Windows 10 comum).
struct Wgc { pool: Direct3D11CaptureFramePool, session: GraphicsCaptureSession, ev: HANDLE, closed: Arc<AtomicBool>, _item: GraphicsCaptureItem, min: (i64, i64), win: Option<(isize, u32)> }
unsafe fn wgc_open(g: &Gpu, kind: &str, id: i64) -> R<(Wgc, SizeInt32)> {
    let item = item_for(kind, id)?.0;
    let size = item.Size()?;
    let win = if kind == "window" { Some((id as isize, win_pid(HWND(id as *mut _)))) } else { None };
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&g.rt, DirectXPixelFormat::B8G8R8A8UIntNormalized, POOL, size)?;
    let ev = CreateEventW(None, false, false, None)?;
    let evv = ev.0 as usize;
    pool.FrameArrived(&windows::Foundation::TypedEventHandler::new(move |_, _| { ARR.fetch_add(1, SeqCst); unsafe { let _ = SetEvent(HANDLE(evv as *mut _)); } Ok(()) }))?;
    let session: GraphicsCaptureSession = pool.CreateCaptureSession(&item)?;
    let _ = session.SetIsCursorCaptureEnabled(true);
    if border_api() { let _ = borderless(); let _ = session.SetIsBorderRequired(false); } // S-3064: sem moldura (com o pedido de acesso antes)
    // S-3056: o Windows segura a captura num intervalo mínimo entre quadros (medido: 14 quadros/s com a tela a 51);
    // pedimos 1 ms (Windows 11 24H2+; versões antigas ignoram) e o ritmo fica com o fps escolhido no laço.
    let min0 = session.MinUpdateInterval().map(|t| t.Duration).unwrap_or(-1);
    let _ = session.SetMinUpdateInterval(windows::Foundation::TimeSpan { Duration: 10_000 });
    let min1 = session.MinUpdateInterval().map(|t| t.Duration).unwrap_or(-1);
    let closed = Arc::new(AtomicBool::new(false));
    let c2 = closed.clone();
    let _ = item.Closed(&windows::Foundation::TypedEventHandler::new(move |_, _| { c2.store(true, SeqCst); Ok(()) })); // janela fechou
    session.StartCapture()?;
    Ok((Wgc { pool, session, ev, closed, _item: item, min: (min0, min1), win }, size))
}
/// S-3121: processo dono da janela (0 = a janela não existe).
fn win_pid(h: HWND) -> u32 { let mut pid = 0u32; unsafe { GetWindowThreadProcessId(h, Some(&mut pid)); } pid }
impl Wgc {
    /// S-3121: a janela compartilhada ainda existe? O evento Closed do Windows nem sempre chega (depende de fila de
    /// mensagens; jogo que trava some sem avisar), então conferimos a própria janela: sumiu, ou o número dela agora é
    /// de outro programa = fechou.
    fn gone(&self) -> Option<&'static str> {
        if self.closed.load(SeqCst) { return Some("a janela fechou"); }
        let (h, pid) = self.win?;
        let hw = HWND(h as *mut _);
        if !unsafe { IsWindow(Some(hw)) }.as_bool() || (pid != 0 && win_pid(hw) != pid) { return Some("a janela fechou"); }
        None
    }
    unsafe fn grab(&mut self, g: &Gpu, src: &ID3D11Texture2D, size: SizeInt32, wait: Duration) -> R<Grab> {
        WaitForSingleObject(self.ev, wait.as_millis() as u32);
        let tc = Instant::now();
        let r = self.take(g, src, size);
        T_COPY.fetch_add(tc.elapsed().as_micros() as u64, SeqCst);
        r
    }
    unsafe fn take(&mut self, g: &Gpu, src: &ID3D11Texture2D, size: SizeInt32) -> R<Grab> {
        // pega o quadro mais novo da captura (os mais velhos são descartados)
        let mut latest = None;
        while let Ok(f) = self.pool.TryGetNextFrame() { latest = Some(f); }
        let Some(f) = latest else { return Ok(Grab::None) };
        let cs = f.ContentSize()?;
        if cs.Width != size.Width || cs.Height != size.Height { // janela mudou de tamanho: tudo novo no tamanho novo
            let ns = SizeInt32 { Width: cs.Width.max(2), Height: cs.Height.max(2) };
            self.pool.Recreate(&g.rt, DirectXPixelFormat::B8G8R8A8UIntNormalized, POOL, ns)?;
            return Ok(Grab::Resized(ns));
        }
        let st: ID3D11Texture2D = f.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()?;
        g.ctx.CopyResource(src, &st);
        let _ = f.Close();
        Ok(Grab::Frame)
    }
}
impl Drop for Wgc {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
        unsafe { let _ = windows::Win32::Foundation::CloseHandle(self.ev); }
    }
}

/// S-3064: Duplicação da Área de Trabalho (só tela inteira; sem moldura em nenhum Windows). O cursor não vem na
/// imagem: guardamos a tela limpa em `desk` e, a cada quadro ou movimento do mouse, copiamos para a entrada do conversor
/// e desenhamos o cursor por cima.
struct Dup { out: IDXGIOutput1, dup: Option<IDXGIOutputDuplication>, desk: ID3D11Texture2D, ox: i32, oy: i32, cur: (i32, i32, isize), hot: (isize, i32, i32), fresh_desk: bool, lost: Option<Instant> }
unsafe fn output_for(hm: HMONITOR) -> R<(IDXGIAdapter1, IDXGIOutput1, DXGI_OUTPUT_DESC)> {
    let f: IDXGIFactory1 = CreateDXGIFactory1()?;
    let mut i = 0;
    while let Ok(a) = f.EnumAdapters1(i) {
        let mut j = 0;
        while let Ok(o) = a.EnumOutputs(j) {
            if let Ok(d) = o.GetDesc() { if d.Monitor == hm { return Ok((a, o.cast()?, d)); } }
            j += 1;
        }
        i += 1;
    }
    Err(fail("a tela não aparece em nenhuma placa"))
}
unsafe fn dup_make(g: &Gpu, out: &IDXGIOutput1) -> R<IDXGIOutputDuplication> {
    if let Ok(o5) = out.cast::<IDXGIOutput5>() { // pede a tela já em BGRA (Windows 10 1703+), igual à outra captura
        if let Ok(d) = o5.DuplicateOutput1(&g.dev, 0, &[DXGI_FORMAT_B8G8R8A8_UNORM]) { return Ok(d); }
    }
    let d = out.DuplicateOutput(&g.dev)?;
    if d.GetDesc().ModeDesc.Format != DXGI_FORMAT_B8G8R8A8_UNORM { return Err(fail("formato da tela não é BGRA")); }
    Ok(d)
}
/// Abre a duplicação da tela nº id. Devolve a placa (dispositivo na placa da tela) e o tamanho.
unsafe fn dup_open(id: i64) -> R<(Gpu, Dup, SizeInt32)> {
    let (ad, out, d) = output_for(monitor_for(id)?)?;
    if d.Rotation != DXGI_MODE_ROTATION_IDENTITY && d.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED { return Err(fail("tela girada")); }
    let g = gpu(Some(&ad))?;
    let dup = dup_make(&g, &out)?;
    let md = dup.GetDesc().ModeDesc;
    let size = SizeInt32 { Width: md.Width as i32, Height: md.Height as i32 };
    let desk = tex(&g, md.Width, md.Height, DXGI_FORMAT_B8G8R8A8_UNORM, 0)?;
    let r = d.DesktopCoordinates;
    Ok((g, Dup { out, dup: Some(dup), desk, ox: r.left, oy: r.top, cur: (i32::MIN, 0, 0), hot: (0, 0, 0), fresh_desk: false, lost: None }, size))
}
impl Dup {
    unsafe fn grab(&mut self, g: &Gpu, src: &ID3D11Texture2D, size: SizeInt32, wait: Duration) -> R<Grab> {
        if self.dup.is_none() { // perdeu a tela (troca de resolução, tela de bloqueio ou do UAC): tenta reabrir
            std::thread::sleep(wait.max(Duration::from_millis(20)));
            let Ok(nd) = dup_make(g, &self.out) else { return Ok(Grab::None) };
            let md = nd.GetDesc().ModeDesc;
            if let Ok(od) = self.out.GetDesc() { self.ox = od.DesktopCoordinates.left; self.oy = od.DesktopCoordinates.top; }
            self.dup = Some(nd);
            self.lost = None;
            self.cur = (i32::MIN, 0, 0);
            if md.Width as i32 != size.Width || md.Height as i32 != size.Height {
                self.desk = tex(g, md.Width, md.Height, DXGI_FORMAT_B8G8R8A8_UNORM, 0)?;
                return Ok(Grab::Resized(SizeInt32 { Width: md.Width as i32, Height: md.Height as i32 }));
            }
        }
        let Some(dup) = self.dup.as_ref() else { return Ok(Grab::None) };
        let mut fi = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut res: Option<IDXGIResource> = None;
        let mut changed = false;
        let ar = dup.AcquireNextFrame(wait.as_millis() as u32, &mut fi, &mut res);
        let tc = Instant::now();
        let r = self.take(g, src, ar, &fi, res, &mut changed);
        T_COPY.fetch_add(tc.elapsed().as_micros() as u64, SeqCst);
        r
    }
    unsafe fn take(&mut self, g: &Gpu, src: &ID3D11Texture2D, ar: R<()>, fi: &DXGI_OUTDUPL_FRAME_INFO, res: Option<IDXGIResource>, changed: &mut bool) -> R<Grab> {
        let Some(dup) = self.dup.as_ref() else { return Ok(Grab::None) };
        match ar {
            Ok(()) => {
                // imagem nova da tela; a 1ª vez copia sempre (a superfície entregue é a tela inteira, mesmo quando só o mouse mexeu)
                if fi.LastPresentTime != 0 || !self.fresh_desk {
                    if let Some(r) = res.as_ref() { let t: ID3D11Texture2D = r.cast()?; g.ctx.CopyResource(&self.desk, &t); *changed = true; self.fresh_desk = true; ARR.fetch_add(1, SeqCst); }
                }
                drop(res);
                let _ = dup.ReleaseFrame();
            }
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {}
            Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => { self.dup = None; self.lost.get_or_insert_with(Instant::now); return Ok(Grab::None); }
            Err(e) => return Err(e),
        }
        if !self.fresh_desk { return Ok(Grab::None); } // ainda sem a 1ª imagem da tela
        let mut ci = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
        let vis = GetCursorInfo(&mut ci).is_ok() && ci.flags.0 & CURSOR_SHOWING.0 != 0 && !ci.hCursor.is_invalid();
        let cur = if vis { (ci.ptScreenPos.x, ci.ptScreenPos.y, ci.hCursor.0 as isize) } else { (i32::MAX, 0, 0) };
        if !*changed && cur == self.cur { return Ok(Grab::None); } // nada mudou
        self.cur = cur;
        g.ctx.CopyResource(src, &self.desk);
        if vis {
            let h = ci.hCursor.0 as isize;
            if self.hot.0 != h { // ponto quente do cursor (a ponta da seta), guardado por cursor
                let mut ii = ICONINFO::default();
                if GetIconInfo(HICON(ci.hCursor.0), &mut ii).is_ok() {
                    self.hot = (h, ii.xHotspot as i32, ii.yHotspot as i32);
                    if !ii.hbmMask.is_invalid() { let _ = DeleteObject(HGDIOBJ(ii.hbmMask.0)); }
                    if !ii.hbmColor.is_invalid() { let _ = DeleteObject(HGDIOBJ(ii.hbmColor.0)); }
                }
            }
            if let Ok(surf) = src.cast::<IDXGISurface1>() {
                if let Ok(hdc) = surf.GetDC(false) {
                    let _ = DrawIconEx(hdc, cur.0 - self.ox - self.hot.1, cur.1 - self.oy - self.hot.2, HICON(ci.hCursor.0), 0, 0, 0, None, DI_NORMAL);
                    let _ = surf.ReleaseDC(None);
                }
            }
        }
        Ok(Grab::Frame)
    }
}

enum Src { Wgc(Wgc), Dup(Dup) }

fn run(gen: u32, kind: String, id: i64, ready: std::sync::mpsc::Sender<std::result::Result<String, String>>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL);
        let r = run_inner(gen, &kind, id, &ready);
        if let Err(e) = r { let _ = ready.send(Err(e.to_string())); let mut w = END_WHY.lock().unwrap_or_else(|e| e.into_inner()); if w.is_empty() { *w = format!("a captura falhou: {}", e.message()); } }
        GEN.compare_exchange(gen, gen + 1, SeqCst, SeqCst).ok();
        MORE.notify_all();
        let _ = MFShutdown();
        CoUninitialize();
    }
}

unsafe fn run_inner(gen: u32, kind: &str, id: i64, ready: &std::sync::mpsc::Sender<std::result::Result<String, String>>) -> R<()> {
    // S-3064: tela inteira num Windows sem "captura sem moldura" = duplicação (sem moldura); o resto = a captura de sempre
    let force = std::env::var("BAGRE_NATCAP").unwrap_or_default();
    let want_dup = kind != "window" && (force == "dxgi" || (force != "wgc" && !border_api()));
    let mut why = String::new();
    let mut opened = None;
    if want_dup {
        match dup_open(id) { Ok(x) => opened = Some(x), Err(e) => why = e.message().to_string() } // falhou: captura de sempre
    }
    let (g, mut srcx, mut size) = match opened {
        Some((g, d, s)) => (g, Src::Dup(d), s),
        None => { let g = gpu(None)?; let (w, s) = wgc_open(&g, kind, id)?; (g, Src::Wgc(w), s) }
    };
    let gdi = matches!(srcx, Src::Dup(_));
    let modo = if gdi { "dxgi" } else { "wgc" };
    let borda = if gdi { "sem-moldura".to_string() } else if border_api() { borderless() } else { "com-moldura".to_string() };
    let mut min = if let Src::Wgc(w) = &srcx { w.min } else { (-1, -1) };
    let mut extra = format!("\"src\":\"{modo}\",\"build\":{},\"borda\":{},\"why\":{}", win_build(), serde_json::to_string(&borda).unwrap_or_default(), serde_json::to_string(&why).unwrap_or_default());
    // 1º par conversor+codificador antes de responder: se a placa não codifica, a página fica sabendo já
    let (mut fps, mut maxh) = (WANT_FPS.load(SeqCst).clamp(5, 60), WANT_H.load(SeqCst));
    let (mut ow, mut oh) = out_size(size.Width as u32, size.Height as u32, maxh);
    let mut cv = conv(&g, size.Width as u32, size.Height as u32, ow, oh, fps, gdi)?;
    let mut enc = enc_open(&g, ow, oh, fps, WANT_BPS.load(SeqCst))?;
    PULLED.store(now_ms(), SeqCst);
    LIVE.store(now_ms(), SeqCst);
    let _ = ready.send(Ok(format!("{{\"enc\":{},\"w\":{ow},\"h\":{oh},\"sw\":{},\"sh\":{},{extra}}}", serde_json::to_string(&enc.name).unwrap_or_default(), size.Width, size.Height)));
    let t0 = Instant::now();
    let (mut have, mut last_enc, mut frames, mut sent, mut drops, mut stat_at, mut stat_f) = (false, Instant::now() - Duration::from_secs(1), 0u64, 0u64, 0u64, Instant::now(), 0u64);
    let mut was_active = false;
    let mut check_at = Instant::now();
    while GEN.load(SeqCst) == gen {
        // S-3121: a janela compartilhada fechou ou o programa caiu: acaba (a página para de compartilhar, como no Parar)
        if check_at.elapsed() >= Duration::from_millis(250) || matches!(&srcx, Src::Wgc(w) if w.closed.load(SeqCst)) {
            check_at = Instant::now();
            if let Src::Wgc(w) = &srcx { if let Some(why) = w.gone() { *END_WHY.lock().unwrap_or_else(|e| e.into_inner()) = why.into(); break; } }
        }
        let interval = Duration::from_micros(1_000_000 / fps as u64);
        let wait = interval.saturating_sub(last_enc.elapsed()).max(Duration::from_millis(1)).min(Duration::from_millis(50));
        // pega a imagem nova (espera no máximo `wait`)
        let got = match &mut srcx {
            Src::Wgc(w) => w.grab(&g, &cv.src, size, wait)?,
            Src::Dup(d) => match d.grab(&g, &cv.src, size, wait) {
                // S-3121: perdeu a tela (jogo em tela cheia fechou, troca de resolução) e não voltou em 2 s: sem isso a imagem
                // ficava parada para sempre; segue pela captura de sempre
                Ok(x) if (d.fresh_desk && d.lost.map_or(true, |t| t.elapsed() < Duration::from_secs(2))) || (!d.fresh_desk && t0.elapsed() < Duration::from_secs(4)) => x,
                r => {
                    // S-3064: a duplicação falhou no meio ou não deu imagem em 4 s: segue pela captura de sempre (com moldura
                    // no Windows 10), sem derrubar quem assiste
                    why = match r { Err(e) => format!("duplicação parou: {}", e.message()), Ok(_) if d.fresh_desk => "duplicação perdeu a tela por 2 s".into(), Ok(_) => "duplicação sem imagem em 4 s".into() };
                    let (w, ns) = wgc_open(&g, kind, id)?;
                    min = w.min;
                    srcx = Src::Wgc(w);
                    let borda = if border_api() { borderless() } else { "com-moldura".to_string() };
                    extra = format!("\"src\":\"wgc\",\"build\":{},\"borda\":{},\"why\":{}", win_build(), serde_json::to_string(&borda).unwrap_or_default(), serde_json::to_string(&why).unwrap_or_default());
                    if ns.Width != size.Width || ns.Height != size.Height { Grab::Resized(ns) } else { Grab::None }
                }
            },
        };
        let idle = now_ms().saturating_sub(PULLED.load(SeqCst));
        if idle > IDLE_END { break; }
        // o que a página pediu mudou (tamanho/fps) ou a fonte mudou de tamanho: conversor+codificador novos; taxa = só ajusta
        let (wf, wh) = (WANT_FPS.load(SeqCst).clamp(5, 60), WANT_H.load(SeqCst));
        let resized = if let Grab::Resized(ns) = got { size = ns; true } else { false };
        if resized || wf != fps || wh != maxh {
            fps = wf; maxh = wh;
            let (nw, nh) = out_size(size.Width as u32, size.Height as u32, maxh);
            drop(enc);
            ow = nw; oh = nh;
            cv = conv(&g, size.Width as u32, size.Height as u32, ow, oh, fps, gdi)?;
            enc = enc_open(&g, ow, oh, fps, WANT_BPS.load(SeqCst))?;
            have = false; KEY.store(true, SeqCst);
            if let Src::Dup(d) = &mut srcx { d.cur = (i32::MIN, 0, 0); } // redesenha na entrada nova
            continue;
        }
        enc.rate(WANT_BPS.load(SeqCst));
        if let Grab::Frame = got { have = true; frames += 1; }
        let snap = SNAP.load(SeqCst);
        let active = now_ms().saturating_sub(LIVE.load(SeqCst)) < IDLE_ENC || snap;
        if active && !was_active { KEY.store(true, SeqCst); }
        was_active = active;
        if !active || !have { continue; }
        let due = last_enc.elapsed() >= interval.mul_f32(0.85);
        let key = KEY.load(SeqCst) || snap;
        let fresh = frames > sent;
        // tela parada não gera quadro; quem acabou de chegar precisa de um inteiro: reenvia a última imagem
        if !(due && (fresh || (key && last_enc.elapsed() > Duration::from_millis(150)))) { continue; }
        let te = Instant::now();
        let nv = blt(&g, &mut cv)?;
        let ts = t0.elapsed().as_nanos() as i64 / 100;
        match enc.feed(&nv, ts, 10_000_000 / fps as i64, key)? {
            true => { if key { KEY.store(false, SeqCst); } if snap { SNAP.store(false, SeqCst); } last_enc = Instant::now(); sent = frames; }
            false => { drops += 1; }
        }
        T_ENC.fetch_add(te.elapsed().as_micros() as u64, SeqCst);
        if stat_at.elapsed() > Duration::from_secs(2) {
            let el = stat_at.elapsed().as_secs_f64();
            let fpsc = (frames - stat_f) as f64 / el;
            let arr = ARR.swap(0, SeqCst) as f64 / el;
            let (tcp, ten) = (T_COPY.swap(0, SeqCst) as f64 / 10_000.0 / el, T_ENC.swap(0, SeqCst) as f64 / 10_000.0 / el); // % do tempo da thread
            set_stats(format!("{{\"enc\":{},\"w\":{ow},\"h\":{oh},\"sw\":{},\"sh\":{},\"fps\":{fps},\"capFps\":{:.1},\"winFps\":{arr:.1},\"copyPct\":{tcp:.1},\"encPct\":{ten:.1},\"bps\":{},\"drops\":{drops},\"minUpd\":[{},{}],{extra}}}", serde_json::to_string(&enc.name).unwrap_or_default(), size.Width, size.Height, fpsc, enc.bps, min.0, min.1));
            stat_at = Instant::now(); stat_f = frames;
        }
    }
    drop(srcx);
    drop(enc);
    drop(cv);
    Ok(())
}

/// Começa a captura nativa (kind "monitor" com o nº da tela, ou "window" com o identificador da janela).
/// Responde só depois do 1º codificador abrir; erro = a página usa o caminho antigo.
#[tauri::command]
pub async fn nat_start(kind: String, id: i64, h: u32, fps: u32, bps: u32) -> std::result::Result<serde_json::Value, String> {
    WANT_H.store(h, SeqCst); WANT_FPS.store(fps, SeqCst); WANT_BPS.store(bps.max(500_000), SeqCst);
    let gen = GEN.fetch_add(1, SeqCst) + 1;
    END_WHY.lock().unwrap_or_else(|e| e.into_inner()).clear();
    { let mut p = PIPE.lock().unwrap_or_else(|e| e.into_inner()); p.data.clear(); p.cfg.clear(); p.cfg_sent = false; p.stats.clear(); }
    KEY.store(true, SeqCst);
    MORE.notify_all();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new().name("natcap".into()).spawn(move || run(gen, kind, id, tx)).map_err(|e| e.to_string())?;
    let info = tauri::async_runtime::spawn_blocking(move || rx.recv_timeout(Duration::from_secs(10))).await.map_err(|e| e.to_string())?.map_err(|_| "a captura nativa não respondeu".to_string())??;
    let mut v: serde_json::Value = serde_json::from_str(&info).unwrap_or_default();
    v["gen"] = gen.into();
    Ok(v)
}

/// A página chama em laço: espera haver quadro pronto (no máximo 250 ms) e devolve
/// [tamanho da config u16][config JSON][quadros com o cabeçalho da transmissão única]. Erro "fim" = a captura acabou.
#[tauri::command]
pub async fn nat_pull(gen: u32, live: bool) -> std::result::Result<tauri::ipc::Response, String> {
    tauri::async_runtime::spawn_blocking(move || {
        PULLED.store(now_ms(), SeqCst);
        if live { LIVE.store(now_ms(), SeqCst); }
        let end = Instant::now() + Duration::from_millis(250);
        let mut p = PIPE.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if GEN.load(SeqCst) != gen { let w = END_WHY.lock().unwrap_or_else(|e| e.into_inner()).clone(); return Err(if w.is_empty() { "fim".to_string() } else { format!("fim: {w}") }); }
            if !p.data.is_empty() { break; }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() { break; }
            p = MORE.wait_timeout(p, left.min(Duration::from_millis(50))).unwrap_or_else(|e| e.into_inner()).0;
        }
        PULLED.store(now_ms(), SeqCst);
        if live { LIVE.store(now_ms(), SeqCst); }
        let cfg = if p.cfg_sent { Vec::new() } else { p.cfg_sent = true; p.cfg.clone().into_bytes() };
        let mut out = Vec::with_capacity(2 + cfg.len() + p.data.len());
        out.extend_from_slice(&(cfg.len() as u16).to_be_bytes());
        out.extend_from_slice(&cfg);
        out.extend_from_slice(&p.data);
        p.data.clear();
        Ok(tauri::ipc::Response::new(out))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Qualidade pedida pela página (altura máxima, fps e taxa): a taxa muda na hora; tamanho/fps reabrem o codificador.
#[tauri::command]
pub fn nat_cfg(h: u32, fps: u32, bps: u32) { WANT_H.store(h, SeqCst); WANT_FPS.store(fps, SeqCst); WANT_BPS.store(bps.max(500_000), SeqCst); }

/// Alguém precisa de um quadro inteiro (acabou de chegar ou perdeu pedaços).
#[tauri::command]
pub fn nat_key() { KEY.store(true, SeqCst); }

/// Ninguém assistindo: codifica 1 quadro inteiro para a prévia de quem compartilha.
#[tauri::command]
pub fn nat_snap() { SNAP.store(true, SeqCst); }

#[tauri::command]
pub fn nat_stats() -> String { PIPE.lock().unwrap_or_else(|e| e.into_inner()).stats.clone() }

#[tauri::command]
pub fn nat_stop() { GEN.fetch_add(1, SeqCst); MORE.notify_all(); }

