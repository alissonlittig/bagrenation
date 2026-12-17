"""S-3054/S-3056 (2.1.0): captura e codificação NATIVAS no app de PC (fora do navegador).
O app compartilha a TELA pela captura do Windows + H.264 na placa (natcap.rs) e manda pela transmissão única:
1) 1 pessoa (site) assiste: imagem chega, codificador da placa, som do PC junto (nível acima do silêncio);
2) 3 pessoas assistindo: as 3 recebem pela transmissão única, 1 codificação só;
3) JANELA (captura de uma janela aberta) chega a quem assiste;
4) reserva: fonte que a captura nativa não abre -> o app volta sozinho ao caminho da 2.0 e a tela chega do mesmo jeito.
S-3064 (2.1.2): a moldura amarela do Windows não aparece na tela enquanto compartilha (bordas da tela comparadas antes x
durante). BAGRE_NATCAP=dxgi força o caminho do Windows 10 (duplicação da tela) e confere que foi ele que rodou.
Uso: python tests/test_s3054_nativo.py <bagrenation.exe> [pasta_prints]"""
import json
import os
import pathlib
import secrets
import subprocess
import sys
import tempfile
import time

from playwright.sync_api import expect, sync_playwright

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import test_app as A  # noqa: E402
import test_s2943_som_tela as S  # noqa: E402  (lê o exe de sys.argv[1])

SHOTS = pathlib.Path(sys.argv[2]) if len(sys.argv) > 2 else None
APP = []
GOT = """() => { const i = window.BAGRENATION.tx().in[0] || {}; return { tx: !!i.tx, frames: i.frames || 0, vw: i.vw || 0, vh: i.vh || 0, codec: i.codec || '' }; }"""


MOTION = """<!doctype html><meta charset=utf-8><title>BAGRENATION teste movimento</title><style>html,body{margin:0;background:#000;overflow:hidden}canvas{width:100vw;height:100vh;display:block}</style>
<canvas id=c width=1280 height=720></canvas><script>const c=document.getElementById('c'),g=c.getContext('2d');let n=0;
function f(){n++;g.fillStyle=`hsl(${n%360} 60% 30%)`;g.fillRect(0,0,1280,720);for(let i=0;i<40;i++){g.fillStyle=`hsl(${(i*37+n*3)%360} 70% 55%)`;g.fillRect((i*97+n*7)%1280,(i*53+n*4)%720,90,60);}
g.fillStyle='#fff';g.font='56px sans-serif';g.fillText('quadro '+n,40,80);requestAnimationFrame(f);}f();</script>"""


def motion_window(p):
    """Janela animada na tela (o 'jogo'): a captura do Windows só entrega quadro quando a imagem muda."""
    f = pathlib.Path(tempfile.gettempdir()) / "bagrenation_s3056_movimento.html"
    f.write_text(MOTION, encoding="utf-8")
    prof = pathlib.Path(tempfile.mkdtemp(prefix="bagre_mov_"))
    # processo próprio: o Playwright abre o Chromium sem janela inicial (--no-startup-window) e o --app não apareceria
    return subprocess.Popen([p.chromium.executable_path, f"--app={f.as_uri()}", f"--user-data-dir={prof}", "--no-first-run", "--no-default-browser-check",
                             "--window-position=0,0", "--window-size=1280,760", "--disable-background-timer-throttling", "--disable-renderer-backgrounding", "--disable-backgrounding-occluded-windows", "--disable-features=CalculateNativeWinOcclusion", "--mute-audio"])


def on_top(title, secs=15):
    """S-3064: a janela animada fica por cima de tudo (outra janela na frente = tela parada = captura sem quadros)."""
    import ctypes
    u = ctypes.windll.user32
    for _ in range(secs * 2):
        h = u.FindWindowW(None, title)
        if h:
            u.SetWindowPos(h, -1, 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0010)  # HWND_TOPMOST, SWP_NOSIZE|SWP_NOMOVE|SWP_NOACTIVATE
            return True
        time.sleep(0.5)
    return False


def site(browser, url, name):
    pg = S.site_page(browser, url, name)
    pg.on("console", lambda m: print(f"   [{name}] {m.text[:300]}", flush=True) if "BAGRENATION" in m.text else None)
    return pg


def join_voice(pg):
    if not pg.locator("#chanVoice").is_visible():
        pg.click("#chanBtn")
    pg.click("#chanVoice")
    expect(pg.locator("#vconn")).to_be_attached()
    pg.mouse.click(683, 10)


def receiving(pg, need_tx=True, timeout=40):
    t0 = time.time()
    r0 = None
    while time.time() - t0 < timeout:
        r = pg.evaluate(GOT)
        if r["vw"] > 0 and (r["tx"] or not need_tx):
            if r0 is None:
                r0 = r
            elif r["frames"] > r0["frames"] + 10 or (not need_tx):
                return r
        time.sleep(0.5)
    diag = APP[0].evaluate("async () => ({ nat: await window.BAGRENATION.nat(), tx: window.BAGRENATION.tx() })") if APP else None
    raise AssertionError(f"quem assiste não recebeu a tela: {pg.evaluate(GOT)} | app: {json.dumps(diag)[:1500]}")


def edge_yellow():
    """Fração de pixels amarelos nas bordas (3 px) de todas as telas: a moldura da captura do Windows é amarela."""
    from PIL import ImageGrab
    im = ImageGrab.grab(all_screens=True).convert("RGB")
    w, h = im.size
    px = im.load()
    pts = [(x, y) for x in range(0, w, 4) for y in (0, 1, 2, h - 3, h - 2, h - 1)] + [(x, y) for y in range(0, h, 4) for x in (0, 1, 2, w - 3, w - 2, w - 1)]
    yl = sum(1 for (x, y) in pts if px[x, y][0] > 200 and px[x, y][1] > 140 and px[x, y][2] < 90)
    return yl / len(pts)


def nat(a):
    return a.evaluate("() => window.BAGRENATION.nat()")


def share(a, src):
    a.evaluate(f"() => {{ window.BAGRENATION.natSource = {json.dumps(src)}; }}")
    a.click("#shareBtn")
    expect(a.locator("#shareBtn")).to_have_class(__import__("re").compile("is-live"), timeout=20000)


def unshare(a, viewers):
    a.click("#shareBtn")
    for pg in viewers:
        expect(pg.locator(".tile video")).to_have_count(0, timeout=15000)


def main():
    base = A.serve()
    env = dict(os.environ, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=A.ARGS)
    app = subprocess.Popen([str(S.EXE), "--minimized"], env=env)
    try:
        with sync_playwright() as p:
            for _ in range(60):
                try:
                    cdp = p.chromium.connect_over_cdp(f"http://127.0.0.1:{A.PORT}")
                    break
                except Exception:
                    time.sleep(0.5)
            a = cdp.contexts[0].pages[0]
            a.set_default_timeout(30000)
            A.wait(a, "!!window.__TAURI__ && document.readyState === 'complete'", 20000)
            browser = p.chromium.launch(channel=os.environ.get("VIEW_CHANNEL") or "chrome", args=["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream", "--mute-audio",
                                                                                          "--autoplay-policy=no-user-gesture-required"])
            mot = motion_window(p)
            time.sleep(2)
            on_top("BAGRENATION teste movimento")
            srv = f"teste-nat-{secrets.token_hex(3)}"
            a.evaluate(f"location.search = '?servidor={srv}'")
            A.wait(a, "document.readyState === 'complete' && location.search.includes('servidor')", 20000)
            time.sleep(1)
            S.app_name(a)
            APP.append(a)
            n0 = nat(a)
            assert n0["ok"], f"captura nativa desligada neste app: {n0}"
            b = site(browser, f"{base}?servidor={srv}", "Site1")
            expect(a.locator("#peopleCount")).to_have_text("2", timeout=45000)
            a.click("#chanVoice")
            expect(a.locator("#vconn")).to_be_visible()
            join_voice(b)
            # 1) tela inteira, 1 pessoa
            y0 = edge_yellow()
            share(a, {"kind": "monitor", "id": 0})
            r = receiving(b)
            st = nat(a)
            y1 = edge_yellow()
            want = os.environ.get("BAGRE_NATCAP", "")
            if want == "dxgi" and st["info"].get("src") == "wgc":
                # o Windows deste PC pode negar a duplicação (Acesso negado): o app tem de voltar sozinho à captura de sempre
                assert st["info"].get("why"), f"pedi a duplicação, rodou a outra sem dizer por quê: {st['info']}"
                print(f"ok: duplicação negada neste PC ({st['info']['why']}) e o app voltou sozinho à captura de sempre", flush=True)
            elif want:
                assert st["info"].get("src") == want, f"pedi a captura {want} e rodou {st['info'].get('src')}: {st['info']}"
            assert y1 - y0 < 0.25, f"moldura amarela na tela durante a captura (bordas amarelas {y0:.2f} -> {y1:.2f}; {st['info']})"
            print(f"ok: sem moldura amarela (bordas amarelas {y0:.2f} -> {y1:.2f}); captura '{st['info'].get('src')}', Windows {st['info'].get('build')}, moldura: {st['info'].get('borda')}", flush=True)
            assert st["on"] and st["info"] and st["info"].get("enc"), f"a captura nativa não ligou: {st}"
            assert st["cfg"] and str(st["cfg"].get("c", "")).startswith("avc1"), f"sem config H.264 da placa: {st}"
            print(f"ok: tela inteira nativa, 1 pessoa: codificador '{st['info']['enc']}' {st['info']['w']}x{st['info']['h']} ({st['cfg']['c']}); site recebe {r['vw']}x{r['vh']}, {r['frames']} quadros pela transmissão única", flush=True)
            print("   placa:", json.dumps(st.get("rust")), flush=True)
            # som do PC junto
            has = b.evaluate("(() => { const v = [...document.querySelectorAll('.tile video')].find((x) => !x.closest('.is-local')); return !!(v && v.srcObject && v.srcObject.getAudioTracks().length); })()")
            assert has, "a tela nativa chegou SEM trilha de áudio"
            sp = S.tone()
            time.sleep(0.3)
            pk = b.evaluate(S.PEAK, 1800)
            sp.wait()
            sa = a.evaluate("window.BAGRENATION.shareAudio()")
            assert pk > 0.003, f"som do PC não chegou junto da tela nativa (pico {pk})"
            assert isinstance(sa, dict) and sa.get("src") == "pc", f"app não mandou o som do PC: {sa}"
            print(f"ok: som do PC junto com a tela nativa (pico {pk:.3f}, {sa.get('src')})", flush=True)
            if SHOTS:
                SHOTS.mkdir(parents=True, exist_ok=True)
                b.screenshot(path=str(SHOTS / "s3056_nativo_1pessoa_site.png"))
            # 2) 3 pessoas
            c = site(browser, f"{base}?servidor={srv}", "Site2")
            d = site(browser, f"{base}?servidor={srv}", "Site3")
            join_voice(c)
            join_voice(d)
            rs = [receiving(pg) for pg in (b, c, d)]
            st = nat(a)
            t = a.evaluate("() => window.BAGRENATION.tx()")
            novo = [o for o in t["out"] if o["tx"]]
            assert len(novo) == 3, f"nem todos pela transmissão única: {t['out']}"
            print(f"ok: 3 pessoas recebem a tela nativa ({', '.join(str(x['vw']) + 'x' + str(x['vh']) for x in rs)}); 1 codificação ({st['info']['enc']})", flush=True)
            unshare(a, (b, c, d))
            # 3) janela
            wins = a.evaluate("() => window.__TAURI__.core.invoke('nat_sources')")
            win = next((w for w in wins if w["kind"] == "window" and "movimento" in w["name"]), None)
            assert win, f"nenhuma janela para compartilhar: {wins}"
            share(a, {"kind": "window", "id": win["id"], "name": win["name"]})
            r = receiving(b)
            st = nat(a)
            assert st["on"], f"captura de janela não ligou: {st}"
            assert st["info"].get("src") == "wgc", f"janela tem de ir pela captura do Windows: {st['info']}"
            y2 = edge_yellow()
            if st["info"].get("borda") == "ok":
                assert y2 - y0 < 0.25, f"moldura amarela na janela com 'sem moldura' liberado ({y0:.2f} -> {y2:.2f})"
            print(f"   janela: moldura '{st['info'].get('borda')}', bordas amarelas {y0:.2f} -> {y2:.2f}", flush=True)
            print(f"ok: janela «{win['name'][:40]}» capturada nativa ({st['info']['sw']}x{st['info']['sh']}); site recebe {r['vw']}x{r['vh']}", flush=True)
            if SHOTS:
                b.screenshot(path=str(SHOTS / "s3056_nativo_janela_site.png"))
            unshare(a, (b, c, d))
            # 4) reserva: janela que não existe -> captura nativa falha -> caminho da 2.0 (navegador)
            share(a, {"kind": "window", "id": 1})
            r = receiving(b, need_tx=False)
            st = nat(a)
            assert not st["on"] and st["fail"] >= 1, f"a reserva não entrou: {st}"
            print(f"ok: reserva: captura nativa falhou ({st['err'][:80]}) e o app voltou ao caminho da 2.0; site recebe {r['vw']}x{r['vh']}", flush=True)
            unshare(a, (b, c, d))
            browser.close()
            mot.kill()
            print("NATIVO OK")
    finally:
        app.terminate()
        try:
            app.wait(timeout=10)
        except Exception:
            app.kill()


if __name__ == "__main__":
    main()
