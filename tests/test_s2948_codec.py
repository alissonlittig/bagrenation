"""S-2948 (1.9.10): a tela compartilhada sai pelo codificador da PLACA de vídeo quando o PC tem um.

Por que: até a 1.9.9 o vídeo da tela era codificado no processador (VP8, libvpx), uma vez por pessoa assistindo: era o
maior gasto de quem compartilha. Agora o app pergunta ao navegador quais codecs a placa codifica (H.264 High, VP9) e
põe esses na frente da oferta.

O teste abre o app de verdade (WebView2), compartilha uma tela sintética 1080p60 em movimento e prova:
 1. com espectador no Chrome (tem H.264): se o PC tem codec da placa, o envio sai nele (não em VP8) e o navegador
    confirma que é a placa (powerEfficientEncoder); se o PC não tem, fica o VP8 de sempre;
 2. o espectador vê a tela (1080p, quadros andando);
 3. um segundo espectador SEM H.264 (Chromium do Playwright) também vê a tela (cai no VP9 da placa ou no VP8);
 4. só UMA pessoa por vez recebe pela placa (três ao mesmo tempo a placa não aguenta: medido, a imagem caía para
    640x360); as outras seguem pelo processador, e com 3 pessoas o envio continua indo a 30 fps;
 5. a placa só entra em 1080p ou mais: baixar para 720p30 devolve todos ao VP8 (como na 1.9.9) e subir de novo
    devolve uma pessoa à placa, sem ninguém parar de ver.
Uso:  python tests/test_s2948_codec.py <bagrenation.exe>
Requer: Playwright + Chromium + Chrome instalado; internet (Worker do BAGRENATION).
"""
import json
import os
import pathlib
import re
import secrets
import subprocess
import sys
import time

from playwright.sync_api import expect, sync_playwright

sys.path.insert(0, str(pathlib.Path(__file__).parent))
_argv = sys.argv
import test_app as A  # noqa: E402
from test_e2e import connected  # noqa: E402

EXE = pathlib.Path(_argv[1])
steps = []
step = lambda s: (steps.append(s), print("ok:", s, flush=True))

FAKE = """(() => { if (window.__fakeGdm) return; window.__fakeGdm = true;
navigator.mediaDevices.getDisplayMedia = async () => {
  const c = Object.assign(document.createElement('canvas'), { width: 1920, height: 1080 }); const g = c.getContext('2d');
  const R = []; for (let i = 0; i < 120; i++) R.push({ x: Math.random() * 1800, y: Math.random() * 1000, w: 20 + Math.random() * 120, h: 20 + Math.random() * 90, vx: (Math.random() - .5) * 14, vy: (Math.random() - .5) * 10, c: `hsl(${Math.random() * 360} 80% 55%)` });
  let n = 0;
  const f = () => { n++; g.fillStyle = '#123'; g.fillRect(0, 0, 1920, 1080);
    for (const r of R) { r.x += r.vx; r.y += r.vy; if (r.x < 0 || r.x > 1800) r.vx *= -1; if (r.y < 0 || r.y > 1000) r.vy *= -1; g.fillStyle = r.c; g.fillRect(r.x, r.y, r.w, r.h); }
    g.fillStyle = '#fff'; g.font = '64px sans-serif'; g.fillText('quadro ' + n, 60, 90); };
  f(); window.__fakeTimer = setInterval(f, 1000 / 60);
  const s = c.captureStream(60); const v = s.getVideoTracks()[0]; const gs = v.getSettings.bind(v);
  v.getSettings = () => ({ ...gs(), displaySurface: 'monitor' });
  const stop = v.stop.bind(v); v.stop = () => { clearInterval(window.__fakeTimer); stop(); };
  return s; }; })();"""

SEEN = """() => { const v = [...document.querySelectorAll('.tile video')].find((x) => !x.closest('.is-local') && x.videoWidth > 0 && !x.paused);
  return v ? { w: v.videoWidth, h: v.videoHeight, t: v.currentTime, n: (v.getVideoPlaybackQuality ? v.getVideoPlaybackQuality().totalVideoFrames : 0) } : null; }"""


def viewer(browser, url, name):
    pg = browser.new_context(viewport={"width": 1366, "height": 768}).new_page()
    # S-3007 (2.0.0): este teste cobre o método ANTIGO (uma codificação por pessoa), que virou a reserva de quem não
    # sabe receber a transmissão única; por isso quem assiste aqui entra com o método novo desligado (txoff).
    pg.add_init_script("try { localStorage.setItem('bagrenation:txoff', '1'); } catch (e) {}")
    pg.set_default_timeout(30000)
    pg.goto(url)
    if pg.locator("#nameDlg").is_visible():
        pg.fill("#homeName", name)
        pg.click("#nameForm [type=submit]")
    connected(pg)
    if not pg.locator("#chanVoice").is_visible():
        pg.click("#chanBtn")
    pg.click("#chanVoice")
    pg.mouse.click(683, 10)
    return pg


def sees(pg, who):
    A.wait(pg, "[...document.querySelectorAll('.tile video')].some((v) => !v.closest('.is-local') && v.videoWidth > 0 && !v.paused)", 40000)
    # S-3059: na troca VP8 <-> placa o vídeo de quem assiste recomeça (currentTime e contador voltam a 0). Se a troca cai
    # entre as 2 amostras a conta dá negativo sem a tela ter parado (falhava igual na 2.0.0); aí mede de novo, 1 vez.
    for _ in range(2):
        a = pg.evaluate(SEEN)
        time.sleep(3)
        b = pg.evaluate(SEEN)
        if not (a and b and b["t"] < a["t"]):
            break
    assert a and b and b["n"] > a["n"] + 20, f"{who}: a tela não anda: {a} -> {b}"
    return b


def main():
    base = A.serve()
    env = dict(os.environ, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=A.ARGS)
    app = subprocess.Popen([str(EXE), "--minimized"], env=env)
    flags = ["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream", "--mute-audio", "--autoplay-policy=no-user-gesture-required"]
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
            a.add_init_script(FAKE)
            srv = f"teste-codec-{secrets.token_hex(3)}"
            a.evaluate(f"location.search = '?servidor={srv}&nat=0'")  # S-3056: caminho da 2.0 (reserva); a captura nativa tem o test_s3054_nativo
            A.wait(a, "document.readyState === 'complete' && location.search.includes('servidor') && !!window.__fakeGdm", 20000)
            time.sleep(1)
            if a.locator("#nameDlg").is_visible():
                a.fill("#homeName", "App")
                a.click("#nameForm [type=submit]")
            connected(a)
            chrome = p.chromium.launch(channel="chrome", args=flags)
            a.click("#chanVoice")
            expect(a.locator("#vconn")).to_be_visible()
            v1 = viewer(chrome, f"{base}?servidor={srv}", "Chrome")
            expect(a.locator("#peopleCount")).to_have_text("2", timeout=45000)
            a.evaluate("""() => { document.querySelector('#qRes [data-v="1080"]').click(); document.querySelector('#qFps [data-v="60"]').click(); }""")
            a.click("#shareBtn")
            expect(a.locator("#shareBtn")).to_have_class(re.compile("is-live"), timeout=15000)
            s1 = sees(v1, "Chrome")
            enc = {}
            t0 = time.time()
            while time.time() - t0 < 30:  # o app confere o codificador a cada 6 s
                enc = a.evaluate("() => BAGRENATION.enc()")
                if enc.get("impl"):
                    break
                time.sleep(1)
            assert enc.get("impl"), f"o app não informou o codificador em 30 s: {enc}"
            if enc.get("gpu"):
                assert re.search(r"H264|VP9", enc["pref"][0], re.I), f"o primeiro codec preferido não é da lista da placa: {enc['pref'][:3]}"
                assert not re.search(r"VP8", enc["impl"], re.I), f"o PC tem codec da placa mas a tela saiu em VP8: {enc}"
                assert enc.get("hw") is True and not enc.get("soft"), f"o codec escolhido não está na placa: {enc}"
                step(f"com placa: a tela sai em {enc['impl']} (placa de vídeo: sim); preferidos: {len(enc['pref'])}")
            else:
                assert re.search(r"VP8", enc["impl"], re.I), f"sem codec da placa o envio deveria ficar no VP8: {enc}"
                step(f"este PC não tem codec da placa: a tela fica em {enc['impl']} como antes")
            t0 = time.time()
            while time.time() - t0 < 40 and s1["h"] < 1000:  # o envio começa menor e sobe até o tamanho escolhido
                time.sleep(2)
                s1 = v1.evaluate(SEEN) or s1
            assert s1["h"] >= 1000, f"o Chrome não chegou a receber 1080p em 40 s: {s1}"
            enc = a.evaluate("() => BAGRENATION.enc()")
            if enc.get("gpu") or enc.get("soft"):
                assert enc.get("gpu") and enc.get("hw") is True and not enc.get("soft"), f"em 1080p a placa deveria seguir codificando: {enc}"
            step(f"o espectador do Chrome vê a tela em {s1['w']}x{s1['h']} com os quadros andando; envio {enc.get('size')} por {enc.get('impl')}")
            plain = p.chromium.launch(args=flags)  # Chromium do Playwright: sem H.264
            v2 = viewer(plain, f"{base}?servidor={srv}", "SemH264")
            s2 = sees(v2, "Chromium sem H.264")
            s1b = sees(v1, "Chrome (depois do 2º entrar)")
            step(f"um espectador sem H.264 também vê a tela ({s2['w']}x{s2['h']}) e o do Chrome continua vendo ({s1b['w']}x{s1b['h']})")
            enc2 = a.evaluate("() => BAGRENATION.enc()")
            assert enc2["viewers"] == 2 and enc2["hwPeers"] == (1 if enc2.get("gpu") else 0), f"a placa deve atender uma pessoa só: {enc2}"
            p3 = a.evaluate("() => BAGRENATION.plan(3)")
            assert p3["fps"] == 30, f"com 3 pessoas o envio deveria ir a 30 fps: {p3}"
            step(f"2 pessoas assistindo: {enc2['hwPeers']} recebe pela placa, a outra pelo processador; com 3 o envio vai a {p3['fps']} fps")
            if enc2.get("gpu"):
                # baixar para 720p30: a placa só entra em 1080p ou mais; em até ~12 s quem estava nela volta ao VP8 e segue vendo
                a.evaluate("""() => { document.querySelector('#qRes [data-v="720"]').click(); document.querySelector('#qFps [data-v="30"]').click(); }""")
                t0 = time.time()
                while time.time() - t0 < 25 and a.evaluate("() => BAGRENATION.enc().hwPeers") != 0:
                    time.sleep(1)
                e3 = a.evaluate("() => BAGRENATION.enc()")
                assert e3["hwPeers"] == 0 and not e3["soft"], f"em 720p ninguém deveria ficar na placa: {e3}"
                s3 = sees(v1, "Chrome em 720p")
                # subir de novo para 1080p60: a primeira pessoa volta para a placa
                a.evaluate("""() => { document.querySelector('#qRes [data-v="1080"]').click(); document.querySelector('#qFps [data-v="60"]').click(); }""")
                t0 = time.time()
                while time.time() - t0 < 25 and a.evaluate("() => BAGRENATION.enc().hwPeers") != 1:
                    time.sleep(1)
                e4 = a.evaluate("() => BAGRENATION.enc()")
                assert e4["hwPeers"] == 1 and not e4["soft"], f"de volta a 1080p uma pessoa deveria receber pela placa: {e4}"
                s4 = sees(v1, "Chrome de volta a 1080p")
                sees(v2, "Chromium sem H.264 de volta a 1080p")
                step(f"720p30: ninguém na placa (igual à 1.9.9), o Chrome segue vendo ({s3['w']}x{s3['h']}); de volta a 1080p60: 1 na placa, todos seguem vendo ({s4['w']}x{s4['h']})")
            a.click("#shareBtn")
            chrome.close()
            plain.close()
    finally:
        subprocess.run(["taskkill", "/F", "/T", "/PID", str(app.pid)], capture_output=True)
    print(f"CODEC DA PLACA OK — {len(steps)} etapas")
    print("RESULTADO", json.dumps({"rc": 0, "etapas": len(steps)}))


if __name__ == "__main__":
    main()
