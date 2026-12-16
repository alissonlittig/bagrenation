// S-3054 (2.1.0): a tela sai do navegador. Até a 2.0 o app capturava a tela pelo WebView2 (getDisplayMedia, o mesmo
// caminho do Google Meet) e codificava na página (WebCodecs); só ler os quadros da captura já custava ~100% de um núcleo.
// Agora o próprio app faz tudo na placa de vídeo, sem passar pela página:
//   Windows Graphics Capture (tela ou janela, com cursor) -> textura na placa -> Video Processor (BGRA -> NV12 e escala,
//   na placa) -> codificador H.264 de hardware do Windows (Media Foundation: Intel QuickSync, NVIDIA NVENC, AMD AMF)
//   -> quadros prontos (Annex-B) numa fila. A página PUXA a fila (nat_pull, igual ao som do PC em sysaudio.rs) e manda os
//   MESMOS bytes a todos pela transmissão única da 2.0 (canal de dados). Quem assiste não muda nada.
// Sem codificador de hardware: nat_start devolve erro e a página volta ao caminho da 2.0 (reserva em software).
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::core::{Interface, GUID};
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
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
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowLongW, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, GWL_EXSTYLE, WS_EX_TOOLWINDOW};

type R<T> = windows::core::Result<T>;
fn fail(msg: &str) -> windows::core::Error { windows::core::Error::new(windows::core::HRESULT(0x8000_4005u32 as i32), msg) }

// ---------- estado dividido com a página ----------
static GEN: AtomicU32 = AtomicU32::new(0); // cada start/stop troca a geração; a captura antiga para sozinha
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
unsafe fn gpu() -> R<Gpu> {
    let mut dev = None;
    let mut ctx = None;
    D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx))?;
    let dev: ID3D11Device = dev.ok_or_else(|| fail("sem placa"))?;
    let ctx: ID3D11DeviceContext = ctx.ok_or_else(|| fail("sem contexto"))?;
    if let Ok(mt) = dev.cast::<ID3D11Multithread>() { let _ = mt.SetMultithreadProtected(true); } // o codificador usa o mesmo dispositivo em outra thread
    let rt: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dev.cast::<IDXGIDevice>()?)?.cast()?;
    Ok(Gpu { vdev: dev.cast()?, vctx: ctx.cast()?, dev, ctx, rt })
}

fn tex(g: &Gpu, w: u32, h: u32, fmt: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT, bind: u32) -> R<ID3D11Texture2D> {
    let d = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: fmt, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: bind, CPUAccessFlags: 0, MiscFlags: 0 };
    let mut t = None;
    unsafe { g.dev.CreateTexture2D(&d, None, Some(&mut t))?; }
    t.ok_or_else(|| fail("textura"))
}

const POOL: i32 = 3; // S-3056: buffers da captura (com 2 o Windows entregava menos quadros com a placa ocupada)
const RING: usize = 4; // quadros NV12 em rodízio: o codificador lê um enquanto o próximo é convertido
struct Conv { src: ID3D11Texture2D, vp: ID3D11VideoProcessor, inv: ID3D11VideoProcessorInputView, outs: Vec<(ID3D11Texture2D, ID3D11VideoProcessorOutputView)>, at: usize }
unsafe fn conv(g: &Gpu, sw: u32, sh: u32, ow: u32, oh: u32, fps: u32) -> R<Conv> {
    let src = tex(g, sw, sh, DXGI_FORMAT_B8G8R8A8_UNORM, (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32)?;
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
        let m = monitors();
        let hm = *m.get(id.max(0) as usize).or(m.first()).ok_or_else(|| fail("nenhuma tela"))?;
        interop.CreateForMonitor(hm)?
    };
    Ok(Item(it))
}

fn set_stats(s: String) { PIPE.lock().unwrap_or_else(|e| e.into_inner()).stats = s; }

fn run(gen: u32, kind: String, id: i64, ready: std::sync::mpsc::Sender<std::result::Result<String, String>>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL);
        let r = run_inner(gen, &kind, id, &ready);
        if let Err(e) = r { let _ = ready.send(Err(e.to_string())); }
        GEN.compare_exchange(gen, gen + 1, SeqCst, SeqCst).ok();
        MORE.notify_all();
        let _ = MFShutdown();
        CoUninitialize();
    }
}

unsafe fn run_inner(gen: u32, kind: &str, id: i64, ready: &std::sync::mpsc::Sender<std::result::Result<String, String>>) -> R<()> {
    let g = gpu()?;
    let item = item_for(kind, id)?.0;
    let mut size = item.Size()?;
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&g.rt, DirectXPixelFormat::B8G8R8A8UIntNormalized, POOL, size)?;
    let ev = CreateEventW(None, false, false, None)?;
    let evv = ev.0 as usize;
    pool.FrameArrived(&windows::Foundation::TypedEventHandler::new(move |_, _| { ARR.fetch_add(1, SeqCst); unsafe { let _ = SetEvent(HANDLE(evv as *mut _)); } Ok(()) }))?;
    let session: GraphicsCaptureSession = pool.CreateCaptureSession(&item)?;
    let _ = session.SetIsCursorCaptureEnabled(true);
    let _ = session.SetIsBorderRequired(false); // Windows 11: sem a moldura amarela
    // S-3056: o Windows segura a captura num intervalo mínimo entre quadros (medido: 14 quadros/s com a tela a 51);
    // pedimos 1 ms (Windows 11 24H2+; versões antigas ignoram) e o ritmo fica com o fps escolhido no laço abaixo.
    let min0 = session.MinUpdateInterval().map(|t| t.Duration).unwrap_or(-1);
    let _ = session.SetMinUpdateInterval(windows::Foundation::TimeSpan { Duration: 10_000 });
    let min1 = session.MinUpdateInterval().map(|t| t.Duration).unwrap_or(-1);
    let closed = Arc::new(AtomicBool::new(false));
    let c2 = closed.clone();
    let _ = item.Closed(&windows::Foundation::TypedEventHandler::new(move |_, _| { c2.store(true, SeqCst); Ok(()) })); // janela fechou
    // 1º par conversor+codificador antes de responder: se a placa não codifica, a página fica sabendo já
    let (mut fps, mut maxh) = (WANT_FPS.load(SeqCst).clamp(5, 60), WANT_H.load(SeqCst));
    let (mut ow, mut oh) = out_size(size.Width as u32, size.Height as u32, maxh);
    let mut cv = conv(&g, size.Width as u32, size.Height as u32, ow, oh, fps)?;
    let mut enc = enc_open(&g, ow, oh, fps, WANT_BPS.load(SeqCst))?;
    session.StartCapture()?;
    PULLED.store(now_ms(), SeqCst);
    LIVE.store(now_ms(), SeqCst);
    let _ = ready.send(Ok(format!("{{\"enc\":{},\"w\":{ow},\"h\":{oh},\"sw\":{},\"sh\":{}}}", serde_json::to_string(&enc.name).unwrap_or_default(), size.Width, size.Height)));
    let t0 = Instant::now();
    let (mut have, mut last_enc, mut frames, mut sent, mut drops, mut stat_at, mut stat_f) = (false, Instant::now() - Duration::from_secs(1), 0u64, 0u64, 0u64, Instant::now(), 0u64);
    let mut was_active = false;
    while GEN.load(SeqCst) == gen && !closed.load(SeqCst) {
        let interval = Duration::from_micros(1_000_000 / fps as u64);
        let wait = interval.saturating_sub(last_enc.elapsed()).max(Duration::from_millis(1)).min(Duration::from_millis(50));
        WaitForSingleObject(ev, wait.as_millis() as u32);
        let idle = now_ms().saturating_sub(PULLED.load(SeqCst));
        if idle > IDLE_END { break; }
        // o que a página pediu mudou: tamanho/fps = conversor+codificador novos; taxa = só ajusta
        let (wf, wh) = (WANT_FPS.load(SeqCst).clamp(5, 60), WANT_H.load(SeqCst));
        if wf != fps || wh != maxh {
            fps = wf; maxh = wh;
            let (nw, nh) = out_size(size.Width as u32, size.Height as u32, maxh);
            drop(enc);
            ow = nw; oh = nh;
            cv = conv(&g, size.Width as u32, size.Height as u32, ow, oh, fps)?;
            enc = enc_open(&g, ow, oh, fps, WANT_BPS.load(SeqCst))?;
            have = false; KEY.store(true, SeqCst);
        }
        enc.rate(WANT_BPS.load(SeqCst));
        // pega o quadro mais novo da captura (os mais velhos são descartados)
        let tc = Instant::now();
        let mut latest = None;
        while let Ok(f) = pool.TryGetNextFrame() { latest = Some(f); }
        if let Some(f) = latest {
            let cs = f.ContentSize()?;
            if cs.Width != size.Width || cs.Height != size.Height { // janela mudou de tamanho: tudo novo no tamanho novo
                size = SizeInt32 { Width: cs.Width.max(2), Height: cs.Height.max(2) };
                pool.Recreate(&g.rt, DirectXPixelFormat::B8G8R8A8UIntNormalized, POOL, size)?;
                drop(enc);
                let (nw, nh) = out_size(size.Width as u32, size.Height as u32, maxh);
                ow = nw; oh = nh;
                cv = conv(&g, size.Width as u32, size.Height as u32, ow, oh, fps)?;
                enc = enc_open(&g, ow, oh, fps, WANT_BPS.load(SeqCst))?;
                have = false; KEY.store(true, SeqCst);
                continue;
            }
            let st: ID3D11Texture2D = f.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()?;
            g.ctx.CopyResource(&cv.src, &st);
            have = true;
            frames += 1;
            let _ = f.Close();
        }
        T_COPY.fetch_add(tc.elapsed().as_micros() as u64, SeqCst);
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
            set_stats(format!("{{\"enc\":{},\"w\":{ow},\"h\":{oh},\"sw\":{},\"sh\":{},\"fps\":{fps},\"capFps\":{:.1},\"winFps\":{arr:.1},\"copyPct\":{tcp:.1},\"encPct\":{ten:.1},\"bps\":{},\"drops\":{drops},\"minUpd\":[{min0},{min1}]}}", serde_json::to_string(&enc.name).unwrap_or_default(), size.Width, size.Height, fpsc, enc.bps));
            stat_at = Instant::now(); stat_f = frames;
        }
    }
    let _ = session.Close();
    let _ = pool.Close();
    drop(enc);
    drop(cv);
    let _ = windows::Win32::Foundation::CloseHandle(ev);
    Ok(())
}

/// Começa a captura nativa (kind "monitor" com o nº da tela, ou "window" com o identificador da janela).
/// Responde só depois do 1º codificador abrir; erro = a página usa o caminho antigo.
#[tauri::command]
pub async fn nat_start(kind: String, id: i64, h: u32, fps: u32, bps: u32) -> std::result::Result<serde_json::Value, String> {
    WANT_H.store(h, SeqCst); WANT_FPS.store(fps, SeqCst); WANT_BPS.store(bps.max(500_000), SeqCst);
    let gen = GEN.fetch_add(1, SeqCst) + 1;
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
            if GEN.load(SeqCst) != gen { return Err("fim".to_string()); }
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

