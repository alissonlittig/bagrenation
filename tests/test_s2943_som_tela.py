"""S-2943 (1.9.8): o som da tela compartilhada pelo app de PC chega a quem assiste, num servidor de teste aberto e
num servidor privado (1.9.7), sem ninguém marcar nada no seletor.

Por que: o seletor do WebView2 158+ traz "Compartilhar áudio do sistema" (tela inteira) e "Compartilhar também o
áudio do aplicativo" (janela) DESLIGADOS. A captura vinha sem trilha de áudio e a 1.9.7 só trocava pelo som do PC
quando a trilha existia: quem assistia não ouvia nada. O teste abre o app de verdade (WebView2, tela inteira
escolhida sozinha, interruptores no padrão = desligados), um site no mesmo servidor, toca um tom baixo por OUTRO
processo (como um jogo) e mede no site: trilha de áudio da tela presente e viva, elemento sem mudo, bytes de áudio
chegando e nível > 0 no que chegou.
Uso:  python tests/test_s2943_som_tela.py <bagrenation.exe> [pasta de prints]
Requer: Playwright + Chromium; internet (Worker do BAGRENATION). Cria um servidor privado de teste e o apaga no fim.
"""
import json
import math
import os
import pathlib
import re
import secrets
import struct
import subprocess
import sys
import tempfile
import time
import wave

from playwright.sync_api import expect, sync_playwright

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import test_app as A  # noqa: E402  (ARGS do WebView2, wait sem eval, serve)
from test_e2e import connected, playing  # noqa: E402

EXE = pathlib.Path(sys.argv[1])
ONLY = os.environ.get("ONLY", "")  # "tela" ou "dj" (vazio = os dois)
SHOTS = pathlib.Path(sys.argv[2]) if len(sys.argv) > 2 else None
steps = []
step = lambda s: (steps.append(s), print("ok:", s, flush=True))

PEAK = """async (ms) => { const v = [...document.querySelectorAll('.tile video')].find((x) => !x.closest('.is-local'));
  const t = v && v.srcObject && v.srcObject.getAudioTracks()[0]; if (!t) return -1;
  const ac = new AudioContext(); await ac.resume(); const an = ac.createAnalyser();
  ac.createMediaStreamSource(new MediaStream([t])).connect(an); const d = new Float32Array(an.fftSize); let pk = 0; const t0 = performance.now();
  while (performance.now() - t0 < ms) { an.getFloatTimeDomainData(d); for (const x of d) pk = Math.max(pk, Math.abs(x)); await new Promise((r) => setTimeout(r, 40)); }
  ac.close(); return pk; }"""


def tone():
    """Tom de 660 Hz, 2,5 s, baixo (-34 dBFS): o 'jogo' tocando no PC de quem transmite."""
    f = pathlib.Path(tempfile.gettempdir()) / "bagrenation_s2943_tom.wav"
    if not f.exists():
        with wave.open(str(f), "wb") as w:
            w.setnchannels(2); w.setsampwidth(2); w.setframerate(48000)
            w.writeframes(b"".join(struct.pack("<h", int(650 * math.sin(2 * math.pi * 660 * i / 48000))) * 2 for i in range(120000)))
    return subprocess.Popen([sys.executable, "-c", f"import winsound; winsound.PlaySound(r'{f}', winsound.SND_FILENAME)"])


def site_page(browser, url, name):
    pg = browser.new_context(viewport={"width": 1366, "height": 768}).new_page()
    pg.set_default_timeout(30000)
    pg.goto(url)
    if pg.locator("#nameDlg").is_visible():
        pg.fill("#homeName", name)
        pg.click("#nameForm [type=submit]")
    connected(pg)
    return pg


def app_name(a):
    if a.locator("#nameDlg").is_visible():
        a.fill("#homeName", "App")
        a.click("#nameForm [type=submit]")
    connected(a)


def check_sound(a, b, where):
    """App transmite a tela inteira (seletor no padrão); o site precisa ouvir."""
    a.click("#chanVoice")
    expect(a.locator("#vconn")).to_be_visible()
    if not b.locator("#chanVoice").is_visible():
        b.click("#chanBtn")
    b.click("#chanVoice")
    expect(b.locator("#vconn")).to_be_attached()
    b.mouse.click(683, 10)  # um gesto na página (quem assiste já clicou em algo)
    A.wait(a, "document.querySelectorAll('#vconn, .vc-row, #people li').length > 0", 10000)
    a.click("#shareBtn")
    expect(a.locator("#shareBtn")).to_have_class(re.compile("is-live"), timeout=15000)
    playing(b, 0)
    sa = a.evaluate("window.BAGRENATION.shareAudio ? window.BAGRENATION.shareAudio() : 'sem shareAudio (versão antiga)'")
    print("   app envia:", sa)
    has = b.evaluate("(() => { const v = [...document.querySelectorAll('.tile video')].find((x) => !x.closest('.is-local')); return !!(v && v.srcObject && v.srcObject.getAudioTracks().length); })()")
    assert has, f"[{where}] a tela chegou SEM trilha de áudio (o bug da 1.9.7)"
    b0 = b.evaluate("async () => (await window.BAGRENATION.screenAudio())[0]")
    sp = tone()
    time.sleep(0.3)
    pk = b.evaluate(PEAK, 1800)
    sp.wait()
    b1 = b.evaluate("async () => (await window.BAGRENATION.screenAudio())[0]")
    print(f"   [{where}] site recebe:", json.dumps(b1), "pico", round(pk, 4))
    assert b1["track"] and b1["state"] == "live", b1
    assert not b1["muted"] and b1["volume"] > 0, f"elemento da tela mudo: {b1}"
    assert b1["bytes"] > b0["bytes"], f"bytes de áudio da tela não aumentaram: {b0['bytes']} -> {b1['bytes']}"
    assert pk > 0.003, f"nível do som da tela recebido = {pk} (silêncio)"
    assert isinstance(sa, dict) and sa["src"] == "pc" and sa["state"] == "live", f"app não mandou o som do PC: {sa}"
    if SHOTS:
        SHOTS.mkdir(parents=True, exist_ok=True)
        b.screenshot(path=str(SHOTS / f"s2943_{where}_site_ouvindo.png"))
    a.click("#shareBtn")  # para de transmitir
    expect(b.locator(".tile video")).to_have_count(0, timeout=15000)
    step(f"{where}: app transmite a tela inteira com o seletor no padrão; o site recebe a trilha de som viva, sem mudo, bytes subindo e nível {pk:.3f} > 0")


DJ_SONGS = ["https://www.youtube.com/watch?v=aqz-KE-bpKQ", "https://www.youtube.com/watch?v=kJQP7kiw5Fk"]
ON = 0.003  # nível RMS acima disso = tem som


def say(pg, text):
    pg.fill("#chatInput", text)
    pg.press("#chatInput", "Enter")


def check_dj(a, b, where):
    """S-2943 E2: o site pede uma música; o app de PC (yt-dlp de verdade) toca e manda pela call; o site ouve."""
    for pg in (a, b):
        if not pg.evaluate("() => BAGRENATION.chans().myVch"):
            pg.click("#chanVoice")
        A.wait(pg, "!!BAGRENATION.chans().myVch", 15000)
    A.wait(b, "BAGRENATION.dj().host !== ''", 30000)  # o site já vê o app de PC como fonte do DJ
    last = {}
    for url in DJ_SONGS:
        say(b, f"!p {url}")
        end = time.time() + 120
        while time.time() < end:
            da = a.evaluate("() => BAGRENATION.dj()")
            db = b.evaluate("() => BAGRENATION.dj()")
            last = {"app": {k: da.get(k) for k in ("host", "me", "st", "id", "err", "loading", "lv", "aud")},
                    "site": {k: db.get(k) for k in ("host", "id", "err", "lv")}}
            la, lb = da.get("lv") or {}, db.get("lv") or {}
            if la.get("role") == "anfitriao" and (la.get("src") or 0) > ON and lb.get("role") == "ouvinte" and (lb.get("out") or 0) > ON:
                break
            time.sleep(1)
        else:
            last["feed"] = b.evaluate("[...document.querySelectorAll('#djFeed > *, #chatLog .msg')].slice(-6).map((x) => x.textContent.trim().slice(0, 160))")
            raise AssertionError(f"[{where}] Bagre DJ não tocou/chegou em 120 s: {json.dumps(last, ensure_ascii=False)[:1800]}")
        print(f"   [{where}] DJ:", json.dumps(last, ensure_ascii=False)[:400])
        step(f"{where}: Bagre DJ — o site pede {url[-11:]}, o app de PC baixa com o yt-dlp, toca (nível {last['app']['lv']['src']:.3f}) e o site ouve pela call (nível {last['site']['lv']['out']:.3f})")
        say(b, "!stop")
        time.sleep(2)


def main():
    base = A.serve()
    env = dict(os.environ, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=A.ARGS)
    app = subprocess.Popen([str(EXE), "--minimized"], env=env)
    pid_srv = ""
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
            # quem assiste não toca o som no alto-falante (--mute-audio): o som do PC capturado pelo app fica só o tom
            browser = p.chromium.launch(args=["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream", "--mute-audio",
                                              "--autoplay-policy=no-user-gesture-required"])

            # 1) servidor aberto de teste (como o BAGRENATION de sempre)
            srv = f"teste-som-{secrets.token_hex(3)}"
            a.evaluate(f"location.search = '?servidor={srv}&nat=0'")  # S-3056: caminho da 2.0 (reserva); a captura nativa tem o test_s3054_nativo
            A.wait(a, "document.readyState === 'complete' && location.search.includes('servidor')", 20000)
            time.sleep(1)
            app_name(a)
            b = site_page(browser, f"{base}?servidor={srv}", "Site")
            for pg in (a, b):
                expect(pg.locator("#peopleCount")).to_have_text("2", timeout=45000)
            if ONLY in ("", "tela"):
                check_sound(a, b, "servidor_antigo")
            if ONLY in ("", "dj"):
                check_dj(a, b, "servidor_antigo")
            b.context.close()

            # 2) servidor privado (1.9.7): o app cria, gera convite; o site entra pelo link
            pid_srv = "p-" + "".join(secrets.choice("abcdefghijklmnopqrstuvwxyz0123456789") for _ in range(16))
            a.evaluate("""(id) => { localStorage.setItem('bagrenation:mk:' + id, JSON.stringify({ name: 'Teste som S-2943', icon: '' }));
              const l = JSON.parse(localStorage.getItem('bagrenation:servers') || '[]'); l.push({ id, name: 'Teste som S-2943', icon: '' });
              localStorage.setItem('bagrenation:servers', JSON.stringify(l)); localStorage.setItem('bagrenation:srv', id); location.search = '?servidor=' + id + '&nat=0'; }""", pid_srv)
            A.wait(a, f"document.readyState === 'complete' && location.search.includes('{pid_srv}')", 20000)
            time.sleep(1)
            app_name(a)
            A.wait(a, "!document.getElementById('admBtn').hidden", 20000)
            a.click("#admBtn")
            a.click("#admInvNew")
            a.click("#admInvNew")
            expect(a.locator("#admInvBox")).to_be_visible(timeout=10000)
            link = a.input_value("#admInvLink")
            a.click("#admDlg [value=no]")
            assert f"&s={pid_srv}" in link, link
            tok = re.search(r"#convite=([^&]+)", link).group(1)
            b = site_page(browser, f"{base}#convite={tok}&s={pid_srv}", "Site")
            assert b.evaluate("new URLSearchParams(location.search).get('servidor') || localStorage.getItem('bagrenation:srv')") == pid_srv
            for pg in (a, b):
                expect(pg.locator("#peopleCount")).to_have_text("2", timeout=45000)
            if ONLY in ("", "tela"):
                check_sound(a, b, "servidor_privado")
            if ONLY in ("", "dj"):
                check_dj(a, b, "servidor_privado")
            b.context.close()
            browser.close()

            # limpeza: apaga o servidor privado de teste
            a.click("#admBtn")
            a.click("#admDelete")
            a.click("#admDelete")
            time.sleep(1.5)
            pid_srv = ""
            step("servidor privado de teste apagado")
    finally:
        subprocess.run(["taskkill", "/F", "/T", "/PID", str(app.pid)], capture_output=True)
    if pid_srv:
        print(f"AVISO: servidor privado de teste {pid_srv} ficou (o teste parou antes de apagar)")
    print(f"SOM DA TELA OK — {len(steps)} etapas")


if __name__ == "__main__":
    main()
