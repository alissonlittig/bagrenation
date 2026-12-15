"""S-2947 (1.9.9): um teste por conserto da auditoria do S-2946 (site, 2 páginas, servidor de teste).

 B1  chat "zumbi": o WebSocket do chat fica aberto mas mudo (repouso, troca de rede). Sem nada chegando há 60 s o
     cliente fecha e conecta de novo sozinho, e as mensagens voltam a chegar.
 B2  uma exceção ao abrir o microfone deixava a fila de aberturas rejeitada para sempre (nada mais abria o microfone).
 B3  a conexão da tela não tinha prazo: resposta perdida = quadro preto "aguardando" para sempre. Agora vence, fecha
     e o app pede de novo.
 B4  sair do canal de voz com o seletor de tela aberto deixava a captura rodando sem ninguém ver.
 B9  enviar por um canal de dados fechando lançava exceção e abortava a manutenção de 5 s.
 A4  plano de envio por espectador: teto somado de 24 Mb/s; em software, 3+ assistindo = 30 fps e 5+ = até 720p;
     com a placa de vídeo codificando, os fps ficam.
Uso:  python tests/test_s2947_auditoria.py
"""
import functools
import http.server
import pathlib
import sys
import threading
import time

from playwright.sync_api import expect, sync_playwright

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import test_e2e as E  # noqa: E402

steps = []
step = lambda s: (steps.append(s), print("ok:", s, flush=True))


def serve():
    h = functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(E.ROOT))
    http.server.SimpleHTTPRequestHandler.log_message = lambda *a: None
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), h)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return f"http://127.0.0.1:{srv.server_address[1]}/"


def wait(pg, expr, timeout=30000):
    pg.wait_for_function(expr, timeout=timeout)


def say(pg, text):
    pg.fill("#chatInput", text)
    pg.press("#chatInput", "Enter")


def main():
    base = serve()
    with sync_playwright() as p:
        browser = E.launch(p)
        a, b = E.page(browser, "A"), E.page(browser, "B")
        E.enter(a, base, "Ana", voice=False)
        E.enter(b, base, "Bia", voice=False)
        for pg in (a, b):
            expect(pg.locator("#peopleCount")).to_have_text("2", timeout=45000)

        # ---- A4: plano por espectador (conta pura) ----
        pl = a.evaluate("""() => { const P = BAGRENATION.plan; const pick = (id, v) => { const b = [...document.getElementById(id).children].find((x) => x.dataset.v === v); if (b) b.click(); };
          pick('qRes', '1080'); pick('qFps', '60');
          return { s1: P(1, false), s3: P(3, false), s5: P(5, false), h3: P(3, true), h6: P(6, true) }; }""")
        print("   plano:", pl)
        assert pl["s1"]["fps"] == 60 and pl["s1"]["h"] == 1080 and 11.0e6 < pl["s1"]["bitrate"] < 11.4e6, pl["s1"]
        assert pl["s3"]["fps"] == 30 and pl["s3"]["h"] == 1080 and pl["s3"]["bitrate"] <= 8e6, pl["s3"]
        assert pl["s5"]["fps"] == 30 and pl["s5"]["h"] == 720 and pl["s5"]["scale"] == 1.5, pl["s5"]
        # S-2948 (1.9.10): a placa só atende UMA pessoa (as outras são codificadas no processador): o plano é o mesmo com ou sem placa
        assert pl["h3"] == pl["s3"], (pl["h3"], pl["s3"])
        assert pl["h6"]["fps"] == 30 and pl["h6"]["h"] == 720 and pl["h6"]["bitrate"] <= 4e6, pl["h6"]
        assert sum([pl["h6"]["bitrate"]] * 6) <= 24e6
        step(f"A4: 1080p60 = {pl['s1']['bitrate'] / 1e6:.1f} Mb/s para 1; 3 assistindo = 30 fps; 5 = 720p30; 6 = {pl['h6']['bitrate'] / 1e6:.1f} Mb/s cada (soma até 24)")

        # ---- B9: enviar por canal fechando não lança ----
        r = a.evaluate("""() => { const c = Object.create(Peer.DataConnection.prototype); c.open = true; let sent = 0;
          c.dc = { readyState: 'closing', send() { sent++; throw new DOMException('fechando', 'InvalidStateError'); } };
          try { c.send({ t: 'ping' }); } catch (e) { return 'lançou: ' + e.name; }
          c.dc.readyState = 'open';
          try { c.send({ t: 'ping' }); } catch (e) { return 'lançou com open: ' + e.name; }
          return 'ok:' + sent; }""")
        assert r == "ok:1", r
        step("B9: enviar por canal de dados fechando não lança mais (e erro no envio não derruba quem chamou)")

        # ---- B1: chat zumbi reconecta sozinho ----
        say(b, "antes do zumbi")
        expect(a.locator("#chatLog")).to_contain_text("antes do zumbi", timeout=15000)
        assert a.evaluate("() => BAGRENATION.chatInfo().open")
        kicked = a.evaluate("() => BAGRENATION.chatZombie()")  # conexão muda há 61 s -> o detector roda
        assert kicked, "o detector não trocou a conexão morta"
        wait(a, "() => { const i = BAGRENATION.chatInfo(); return i.open && i.ok && !i.deafIsCurrent; }", 30000)
        say(b, "depois do zumbi")
        expect(a.locator("#chatLog")).to_contain_text("depois do zumbi", timeout=20000)
        say(a, "ana voltou")
        expect(b.locator("#chatLog")).to_contain_text("ana voltou", timeout=20000)
        step("B1: chat mudo há 61 s = o cliente fecha e conecta de novo sozinho; mensagens voltam a chegar e a sair sem recarregar")

        # ---- B2: erro ao abrir o microfone não trava a fila ----
        for pg in (a, b):
            E.join_voice(pg)
        wait(a, "() => BAGRENATION.micInfo().live", 20000)
        a.evaluate("""() => { const real = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices); let n = 0;
          navigator.mediaDevices.getUserMedia = async (c) => { if (n++ === 0) return new MediaStream(); return real(c); }; }""")
        a.evaluate("() => BAGRENATION.micOpen()")  # 1ª: captura sem trilha (antes: exceção e fila morta)
        time.sleep(0.5)
        a.evaluate("() => BAGRENATION.micOpen()")  # 2ª: precisa abrir
        wait(a, "() => BAGRENATION.micInfo().live", 15000)
        step("B2: uma abertura de microfone que falha não trava as próximas (a seguinte abriu)")

        # ---- B3: conexão da tela com prazo ----
        for pg in (a, b):
            pg.evaluate("() => { Peer.MediaConnection.WAIT = 4000; }")
        b.evaluate("() => { const P = Peer.MediaConnection.prototype; window.__ans = P.answer; window.__lost = 0; P.answer = function () { window.__lost++; }; }")  # a resposta "se perde"
        a.click("#shareBtn")
        expect(a.locator("#shareBtn")).to_have_class(__import__("re").compile("is-live"), timeout=15000)
        wait(b, "() => window.__lost >= 1", 15000)
        time.sleep(1)
        assert b.locator(".tile video").count() == 0 or not b.evaluate("() => { const v = document.querySelector('.tile video'); return !!(v && v.videoWidth); }")
        b.evaluate("() => { Peer.MediaConnection.prototype.answer = window.__ans; }")  # a rede voltou
        expect(b.locator(".tile video").first).to_be_visible(timeout=45000)  # só chega se a conexão presa venceu e o app pediu de novo
        E.playing(b, 0)
        lost = b.evaluate("() => window.__lost")
        step(f"B3: {lost} resposta(s) da tela perdida(s): a conexão presa venceu em 4 s (25 s no app), o app pediu de novo e a imagem chegou")
        a.click("#shareBtn")
        expect(b.locator(".tile video")).to_have_count(0, timeout=15000)

        # ---- B4: sair da voz com o seletor aberto ----
        a.evaluate("""() => { const real = navigator.mediaDevices.getDisplayMedia; window.__cap = null;
          navigator.mediaDevices.getDisplayMedia = async (o) => { await new Promise((r) => setTimeout(r, 1500)); const s = await real(o); window.__cap = s; return s; }; }""")
        a.click("#shareBtn")
        time.sleep(0.4)
        a.evaluate("() => BAGRENATION.leaveVoice()")  # saiu do canal enquanto o seletor estava aberto
        wait(a, "() => !!window.__cap", 10000)
        time.sleep(0.8)
        st = a.evaluate("() => ({ tracks: window.__cap.getTracks().map((t) => t.readyState), enc: BAGRENATION.enc(), voz: BAGRENATION.micInfo().inVoice })")
        print("   B4:", st)
        assert not st["voz"] and not st["enc"]["sharing"], f"ficou transmitindo fora do canal: {st}"
        assert all(x == "ended" for x in st["tracks"]), f"a captura ficou rodando: {st['tracks']}"
        step("B4: saiu do canal com o seletor de tela aberto: a captura é parada e nada fica transmitindo")

        bad = [e for e in E.errors if "favicon" not in e and "ERR_" not in e]
        browser.close()
    if bad:
        print("AVISO console:", bad[:6])
    print(f"AUDITORIA OK — {len(steps)} etapas")


if __name__ == "__main__":
    main()
