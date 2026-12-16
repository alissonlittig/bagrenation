"""S-2947 (1.9.9): o Bagre DJ toca em STREAMING no app de PC e o som do PC da tela chega pelo caminho novo.

Por que: até a 1.9.8 o app baixava a música INTEIRA (yt-dlp -o -) antes do primeiro som: música longa demorava e
travava. Agora o app só acha o endereço direto e o <audio> toca por https://djstream.localhost/<id>, que o app atende
repassando o áudio do YouTube em pedaços. E o som do PC da tela compartilhada deixou de ir em 50 blocos por segundo
pelo canal do Tauri: a página puxa (sys_audio_pull).

O teste abre o app de verdade (WebView2 + yt-dlp de verdade) e um site ouvindo, num servidor de teste, e prova:
 1. música longa (10 min, 10,2 MB): o som sai no app e chega ao site; o endereço do <audio> é o djstream;
 2. 10 s depois o app repassou bem menos que o arquivo e o <audio> não tem a música inteira no buffer;
 3. pular para 5:00 continua tocando (pedido por faixa de bytes no meio do arquivo);
 4. a próxima da fila já fica com o endereço resolvido antes de ser pulada, e começa mais rápido que a primeira;
 5. nenhum arquivo de música/vídeo na pasta de dados do app depois de tocar;
 6. tela inteira: o site ouve o som do PC e a página do app puxou o som (pulls > 0).
Uso:  python tests/test_s2947_dj_stream.py <bagrenation.exe> [pasta de prints]      (ONLY=dj ou ONLY=tela)
Requer: Playwright + Chromium; internet (Worker do BAGRENATION e YouTube).
"""
import json
import os
import pathlib
import secrets
import subprocess
import sys
import time

from playwright.sync_api import expect, sync_playwright

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import test_app as A  # noqa: E402
import test_s2943_som_tela as T  # noqa: E402  (site_page, app_name, say, check_sound)

EXE = pathlib.Path(sys.argv[1])
ONLY = os.environ.get("ONLY", "")
LONG, LONG_BYTES = "aqz-KE-bpKQ", 10206682  # Big Buck Bunny, 10 min 35 s
NEXT = "kJQP7kiw5Fk"
ON = 0.003
DATA = pathlib.Path(os.environ["LOCALAPPDATA"]) / "io.github.alissonlittig.bagrenation"
MEDIA = {".webm", ".m4a", ".mp3", ".mp4", ".mkv", ".opus", ".ogg", ".wav", ".aac", ".flac", ".part", ".ytdl"}
steps = []
step = lambda s: (steps.append(s), print("ok:", s, flush=True))
inv = lambda a, cmd, args=None: a.evaluate("([c, x]) => window.__TAURI__.core.invoke(c, x)", [cmd, args or {}])
dj = lambda pg: pg.evaluate("() => BAGRENATION.dj()")


def media_files():
    """Arquivos de música/vídeo na pasta de dados do app (fora o WebView2, que não guarda mídia: Cache-Control no-store)."""
    out = []
    for f in DATA.rglob("*"):
        if "EBWebView" in f.parts:
            continue
        if f.is_file() and f.suffix.lower() in MEDIA:
            out.append(str(f))
    return out


def hear(a, b, vid, limit=120):
    """Espera o app tocar `vid` e o site ouvir; devolve (s até o app tocar, s até o site ouvir, estado do app)."""
    t0 = time.time()
    t_app = None
    last = {}
    while time.time() - t0 < limit:
        da, db = dj(a), dj(b)
        la, lb = da.get("lv") or {}, db.get("lv") or {}
        last = {"app": {k: da.get(k) for k in ("host", "st", "pid", "err", "loading", "lv", "src", "soundMs")}, "site": {k: db.get(k) for k in ("host", "err", "lv")}}
        if da.get("pid") == vid and (la.get("src") or 0) > ON:
            t_app = t_app or time.time() - t0
            if (lb.get("out") or 0) > ON:
                return t_app, time.time() - t0, da
        time.sleep(0.25)
    raise AssertionError(f"Bagre DJ não tocou {vid} em {limit} s: {json.dumps(last, ensure_ascii=False)[:1500]}")


def check_stream(a, b):
    for pg in (a, b):
        if not pg.evaluate("() => BAGRENATION.chans().myVch"):
            pg.click("#chanVoice")
        A.wait(pg, "!!BAGRENATION.chans().myVch", 15000)
    b.mouse.click(683, 10)
    A.wait(b, "BAGRENATION.dj().host !== ''", 30000)
    before = media_files()
    s0 = inv(a, "dj_stats")

    T.say(b, f"!p https://www.youtube.com/watch?v={LONG}")
    t_app, t_site, da = hear(a, b, LONG)
    assert str(da.get("src", "")).startswith(("https://djstream.localhost/", "http://djstream.localhost/")), f"o <audio> não usa o djstream: {da.get('src')!r}"
    step(f"música de 10 min: som no app em {t_app:.1f} s e no site em {t_site:.1f} s depois do pedido (do endereço resolvido ao som: {da.get('soundMs')} ms); <audio> em {da['src']}")

    time.sleep(10)
    s1, d1 = inv(a, "dj_stats"), dj(a)
    served = s1["served"] - s0["served"]
    print("   depois de 10 s:", json.dumps(s1), "buffer", round(d1["buf"], 1), "de", round(d1["dur"], 1), "s")
    assert d1["dur"] > 600, f"duração errada: {d1['dur']}"
    assert 0 < served < LONG_BYTES * 0.6, f"repassou {served} bytes de {LONG_BYTES}: baixou (quase) tudo"
    assert d1["buf"] < d1["dur"] - 120, f"o <audio> tem a música inteira no buffer: {d1['buf']} de {d1['dur']}"
    step(f"streaming de verdade: 10 s depois o app repassou {served / 1e6:.1f} MB de {LONG_BYTES / 1e6:.1f} MB em {s1['reqs'] - s0['reqs']} pedaços; buffer do <audio> até {d1['buf']:.0f} s de {d1['dur']:.0f} s")

    T.say(b, "!seek 5:00")
    end = time.time() + 30
    while time.time() < end:
        d = dj(a)
        if d.get("ct", 0) > 298 and ((d.get("lv") or {}).get("src") or 0) > ON and ((dj(b).get("lv") or {}).get("out") or 0) > ON:
            break
        time.sleep(0.3)
    else:
        raise AssertionError(f"!seek 5:00 não voltou a tocar: {json.dumps({k: d.get(k) for k in ('ct', 'st', 'lv', 'err')})}")
    step(f"pular para 5:00 segue tocando (tempo {d['ct']:.0f} s) e o site continua ouvindo")

    r0 = inv(a, "dj_stats")["resolved"]
    T.say(b, f"!p https://www.youtube.com/watch?v={NEXT}")
    end = time.time() + 60
    while time.time() < end and inv(a, "dj_stats")["resolved"] <= r0:
        time.sleep(0.5)
    r1 = inv(a, "dj_stats")
    assert r1["resolved"] > r0, f"a próxima da fila não foi resolvida antes da hora: {r1}"
    assert dj(a).get("pid") == LONG, "a primeira deveria seguir tocando enquanto a próxima é preparada"
    T.say(b, "!skip")
    t2_app, t2_site, d2 = hear(a, b, NEXT, 60)
    assert t2_app < max(4.0, t_app), f"a próxima demorou {t2_app:.1f} s (a primeira levou {t_app:.1f} s)"
    step(f"próxima da fila pré-resolvida: depois do !skip o som saiu no app em {t2_app:.1f} s e no site em {t2_site:.1f} s (a primeira: {t_app:.1f} s)")

    T.say(b, "!stop")
    time.sleep(2)
    after = media_files()
    assert not after, f"arquivo de música em disco: {after}"
    step(f"0 arquivo de música/vídeo na pasta de dados do app (antes {len(before)}, depois {len(after)}); estatística final {json.dumps(inv(a, 'dj_stats'))}")


def main():
    base = A.serve()
    env = dict(os.environ, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=A.ARGS)
    app = subprocess.Popen([str(EXE), "--minimized"], env=env)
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
            browser = p.chromium.launch(args=["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream", "--mute-audio",
                                              "--autoplay-policy=no-user-gesture-required"])
            srv = f"teste-dj-{secrets.token_hex(3)}"
            a.evaluate(f"location.search = '?servidor={srv}&nat=0'")  # S-3056: caminho da 2.0 (reserva); a captura nativa tem o test_s3054_nativo
            A.wait(a, "document.readyState === 'complete' && location.search.includes('servidor')", 20000)
            time.sleep(1)
            T.app_name(a)
            b = T.site_page(browser, f"{base}?servidor={srv}", "Site")
            for pg in (a, b):
                expect(pg.locator("#peopleCount")).to_have_text("2", timeout=45000)
            if ONLY in ("", "tela"):
                T.check_sound(a, b, "s2947")
                steps.extend(T.steps[-1:])
            if ONLY in ("", "dj"):
                check_stream(a, b)
            b.context.close()
            browser.close()
    finally:
        subprocess.run(["taskkill", "/F", "/T", "/PID", str(app.pid)], capture_output=True)
    print(f"DJ EM STREAMING OK — {len(steps)} etapas")


if __name__ == "__main__":
    main()
