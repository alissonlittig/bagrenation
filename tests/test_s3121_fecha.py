"""S-3121 (2.1.3): o jogo/janela compartilhada FECHA ou CAI -> o compartilhamento para sozinho em até 2 s, igual ao Parar
(quem assiste deixa de ver a tela, o codificador é solto e o botão volta a "Compartilhar tela").
1) captura nativa de JANELA, o programa da janela cai (processo morto, como um crash);
2) captura nativa de JANELA, a janela é fechada normalmente (WM_CLOSE);
3) TELA INTEIRA nativa: fechar uma janela qualquer NÃO para a transmissão (a tela continua existindo);
4) caminho antigo (getDisplayMedia, site no Chrome): a janela compartilhada cai -> a transmissão para.
Uso: python tests/test_s3121_fecha.py <bagrenation.exe> [pasta_prints]"""
import ctypes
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
import test_s3054_nativo as N  # noqa: E402

LIMITE = 2.0
u32 = ctypes.windll.user32
RES = []


def janela(p, titulo):
    """Janela animada com título próprio, num processo só dela (o 'jogo')."""
    html = N.MOTION.replace("BAGRENATION teste movimento", titulo)
    f = pathlib.Path(tempfile.gettempdir()) / f"bagrenation_s3121_{secrets.token_hex(3)}.html"
    f.write_text(html, encoding="utf-8")
    prof = pathlib.Path(tempfile.mkdtemp(prefix="bagre_fecha_"))
    pr = subprocess.Popen([p.chromium.executable_path, f"--app={f.as_uri()}", f"--user-data-dir={prof}", "--no-first-run", "--no-default-browser-check",
                           "--window-position=40,40", "--window-size=960,600", "--disable-background-timer-throttling", "--disable-renderer-backgrounding",
                           "--disable-backgrounding-occluded-windows", "--disable-features=CalculateNativeWinOcclusion", "--mute-audio"])
    assert N.on_top(titulo), f"a janela «{titulo}» não abriu"
    return pr


def matar(pr):
    """Derruba o programa da janela inteiro (como um jogo que crasha)."""
    subprocess.run(["taskkill", "/F", "/T", "/PID", str(pr.pid)], capture_output=True)


def fechar(titulo):
    h = u32.FindWindowW(None, titulo)
    assert h, f"janela «{titulo}» não achada"
    u32.PostMessageW(h, 0x0010, 0, 0)  # WM_CLOSE


def ao_vivo(pg):
    return pg.evaluate("() => document.querySelector('#shareBtn').classList.contains('is-live')")


def vendo(pg):
    return pg.evaluate("() => [...document.querySelectorAll('.tile video')].filter((v) => !v.closest('.is-local')).length")


def cronometro(sharer, viewer, acao, nome):
    """Faz a ação (fecha/derruba) e mede quanto tempo até o botão voltar e quem assiste deixar de ver a tela."""
    t0 = time.time()
    acao()
    t_app = t_view = None
    while time.time() - t0 < 10:
        dt = time.time() - t0
        if t_app is None and not ao_vivo(sharer):
            t_app = dt
        if t_view is None and vendo(viewer) == 0:
            t_view = dt
        if t_app is not None and t_view is not None:
            break
        time.sleep(0.05)
    RES.append({"caso": nome, "parou_s": t_app, "quem_assiste_s": t_view})
    assert t_app is not None and t_app <= LIMITE, f"{nome}: o compartilhamento não parou em {LIMITE} s (parou em {t_app})"
    assert t_view is not None and t_view <= LIMITE, f"{nome}: quem assiste ainda via a tela depois de {LIMITE} s ({t_view})"
    print(f"ok: {nome}: parou em {t_app:.2f} s; quem assiste deixou de ver em {t_view:.2f} s", flush=True)


def main():
    base = A.serve()
    env = dict(os.environ, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=A.ARGS)
    app = subprocess.Popen([str(S.EXE), "--minimized"], env=env)
    shots = pathlib.Path(sys.argv[2]) if len(sys.argv) > 2 else None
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
            srv = f"teste-fecha-{secrets.token_hex(3)}"
            a.evaluate(f"location.search = '?servidor={srv}'")
            A.wait(a, "document.readyState === 'complete' && location.search.includes('servidor')", 20000)
            time.sleep(1)
            S.app_name(a)
            N.APP.append(a)
            assert N.nat(a)["ok"], "captura nativa desligada neste app"
            b = N.site(browser, f"{base}?servidor={srv}", "Site1")
            expect(a.locator("#peopleCount")).to_have_text("2", timeout=45000)
            a.click("#chanVoice")
            expect(a.locator("#vconn")).to_be_visible()
            N.join_voice(b)

            def janela_nativa(titulo):
                wins = a.evaluate("() => window.__TAURI__.core.invoke('nat_sources')")
                w = next((x for x in wins if x["kind"] == "window" and titulo in x["name"]), None)
                assert w, f"janela «{titulo}» não aparece para compartilhar: {[x['name'] for x in wins]}"
                N.share(a, {"kind": "window", "id": w["id"], "name": w["name"]})
                N.receiving(b)
                st = N.nat(a)
                assert st["on"] and st["info"].get("src") == "wgc", f"captura nativa da janela não ligou: {st}"

            # 1) a janela cai (programa morto)
            t1 = "BAGRENATION teste fecha 1"
            pr = janela(p, t1)
            janela_nativa(t1)
            cronometro(a, b, lambda: matar(pr), "janela nativa, programa caiu")
            st = N.nat(a)
            assert not st["on"], f"a captura nativa continuou ligada: {st}"
            assert "janela fechou" in (st.get("err") or ""), f"o app não disse que a janela fechou: {st.get('err')}"
            if shots:
                shots.mkdir(parents=True, exist_ok=True)
                a.screenshot(path=str(shots / "s3121_app_depois_do_crash.png"))
            # 2) a janela é fechada normalmente
            t2 = "BAGRENATION teste fecha 2"
            pr2 = janela(p, t2)
            janela_nativa(t2)
            cronometro(a, b, lambda: fechar(t2), "janela nativa, fechada")
            matar(pr2)
            # 3) tela inteira: uma janela fechar não para nada
            t3 = "BAGRENATION teste fecha 3"
            pr3 = janela(p, t3)
            N.share(a, {"kind": "monitor", "id": 0})
            N.receiving(b)
            matar(pr3)
            time.sleep(3)
            assert ao_vivo(a) and vendo(b) == 1, "tela inteira parou porque uma janela fechou (não devia)"
            print("ok: tela inteira continua depois que uma janela fecha", flush=True)
            N.unshare(a, (b,))
            # 4) caminho antigo (site no Chrome, getDisplayMedia da janela)
            t4 = "BAGRENATION teste fecha 4"
            pr4 = janela(p, t4)
            gb = p.chromium.launch(channel=os.environ.get("VIEW_CHANNEL") or "chrome", headless=False,
                                   args=[f"--auto-select-desktop-capture-source={t4}", "--use-fake-device-for-media-stream", "--mute-audio", "--window-position=1000,40", "--window-size=900,700"])
            c = N.site(gb, f"{base}?servidor={srv}", "Site2")
            N.join_voice(c)
            c.click("#shareBtn")
            expect(c.locator("#shareBtn")).to_have_class(__import__("re").compile("is-live"), timeout=20000)
            surf = c.evaluate("() => { const v = document.querySelector('.is-local video'); const t = v && v.srcObject && v.srcObject.getVideoTracks()[0]; return t ? t.getSettings().displaySurface + '|' + t.label : ''; }")
            assert surf.startswith("window"), f"o site não pegou a janela de teste: {surf}"
            A.wait(b, "[...document.querySelectorAll('.tile video')].filter((v) => !v.closest('.is-local') && v.videoWidth > 0).length >= 1", 40000)
            cronometro(c, b, lambda: matar(pr4), "caminho antigo (navegador), janela caiu")
            gb.close()
            browser.close()
            print("RESULTADOS", json.dumps(RES), flush=True)
            print("FECHA OK")
    finally:
        app.terminate()
        try:
            app.wait(timeout=10)
        except Exception:
            app.kill()


if __name__ == "__main__":
    main()
