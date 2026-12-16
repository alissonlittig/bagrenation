"""S-3009 (2.0.0): o som da tela pela TRANSMISSÃO ÚNICA, no app de PC. Com duas pessoas assistindo o app manda a tela
pelo método novo (uma codificação, canal de dados) e o som do PC como faixa de áudio na mesma conexão: quem assiste
precisa receber a trilha viva, sem mudo, com bytes subindo e nível acima do silêncio (mesmas contas do test_s2943).
Uso: python tests/test_s3009_som_tx.py <bagrenation.exe> [pasta_prints]"""
import os
import pathlib
import secrets
import subprocess
import sys
import time

from playwright.sync_api import expect, sync_playwright

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import test_app as A  # noqa: E402
import test_s2943_som_tela as S  # noqa: E402  (lê o exe de sys.argv[1])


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
            browser = p.chromium.launch(args=["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream", "--mute-audio",
                                              "--autoplay-policy=no-user-gesture-required"])
            srv = f"teste-somtx-{secrets.token_hex(3)}"
            a.evaluate(f"location.search = '?servidor={srv}&nat=0'")  # S-3056: caminho da 2.0 (reserva); a captura nativa tem o test_s3054_nativo
            A.wait(a, "document.readyState === 'complete' && location.search.includes('servidor')", 20000)
            time.sleep(1)
            S.app_name(a)
            b = S.site_page(browser, f"{base}?servidor={srv}", "Site")
            c = S.site_page(browser, f"{base}?servidor={srv}", "Site2")
            for pg in (a, b, c):
                expect(pg.locator("#peopleCount")).to_have_text("3", timeout=45000)
            # a segunda pessoa já está na voz quando o app começa a transmitir: as duas recebem pela transmissão única
            if not c.locator("#chanVoice").is_visible():
                c.click("#chanBtn")
            c.click("#chanVoice")
            expect(c.locator("#vconn")).to_be_attached()
            c.mouse.click(683, 10)
            b.evaluate("""() => { window.__sawTx = false; setInterval(() => { const i = window.BAGRENATION.tx().in[0];
              if (i && i.tx && i.audio && i.frames > 3) window.__sawTx = true; }, 200); }""")
            a.evaluate("""() => { window.__tx2 = null; setInterval(() => { const t = window.BAGRENATION.tx();
              if (t.frames > 3 && t.out.filter((x) => x.tx).length >= 2) window.__tx2 = { codec: t.codec, hw: t.hw, w: t.w, h: t.h }; }, 200); }""")
            S.check_sound(a, b, "transmissao_unica")
            saw = b.evaluate("window.__sawTx")
            tx2 = a.evaluate("window.__tx2")
            assert saw, "quem assiste NÃO recebeu a tela com som pela transmissão única"
            assert tx2, "o app não mandou a tela pela transmissão única para as duas pessoas"
            print(f"ok: som da tela pela transmissão única no app de PC; codificador {tx2['codec']} (placa: {'sim' if tx2['hw'] else 'não'}) {tx2['w']}x{tx2['h']} para 2 pessoas")
            browser.close()
            print("SOM TX OK")
    finally:
        app.terminate()
        try:
            app.wait(timeout=10)
        except Exception:
            app.kill()


if __name__ == "__main__":
    main()
