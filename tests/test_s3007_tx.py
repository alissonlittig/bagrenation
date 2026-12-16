"""S-3007 (2.0.0): transmissão única. Quem compartilha codifica a tela UMA vez (WebCodecs) e manda os mesmos quadros
a cada pessoa por canal de dados; quem não sabe receber assim (ou cuja rede não acompanha) segue no método antigo.
4 abas: Ana compartilha; Bruno e Caio assistem pelo método novo; Dani é uma versão antiga (método novo desligado).
Uso: python tests/test_s3007_tx.py [url] [pasta_prints]"""
import functools, http.server, pathlib, sys, threading
from playwright.sync_api import expect, sync_playwright
sys.path.insert(0, str(pathlib.Path(__file__).parent))
import test_e2e as T

TX = "() => window.BAGRENATION.tx()"
SCR = "() => window.BAGRENATION.screen()"
def tx(pg): return pg.evaluate(TX)
def out(pg, name): return next((x for x in tx(pg)["out"] if x["name"] == name), None)
def inn(pg, name): return next((x for x in tx(pg)["in"] if x["name"] == name), None)
def peer(pg, name): return next(x for x in pg.evaluate(SCR) if x["name"] == name)
def kbps(pg, name, key, ms=3000):
    a = peer(pg, name)[key]; pg.wait_for_timeout(ms); b = peer(pg, name)[key]
    return (b - a) * 8 / ms
def wait_out(pg, name, is_tx, timeout=20000):
    pg.wait_for_function("([n, t]) => { const o = window.BAGRENATION.tx().out.find(x => x.name === n); return !!o && o.tx === t && (t ? o.open && o.frames > 3 : true); }", arg=[name, is_tx], timeout=timeout)
def video_senders(pg):  # quantas codificações de vídeo da TELA o navegador está fazendo pelo método antigo
    return sum(1 for x in tx(pg)["out"] if not x["tx"])

def run(base, shots):
    T.SHOTS = shots
    with sync_playwright() as p:
        br = T.launch(p)
        a = T.page(br, "Ana"); T.enter(a, base, "Ana")
        b = T.page(br, "Bruno"); T.enter(b, base, "Bruno")
        c = T.page(br, "Caio"); T.enter(c, base, "Caio")
        for pg in (a, b, c): T.voice_ready(pg, 2)
        cap = tx(a)
        assert cap["send"] and cap["recv"], cap
        # 1) Ana compartilha: Bruno e Caio recebem pelo método novo, de UM codificador
        a.click("#shareBtn")
        T.playing(b); T.playing(c)
        wait_out(a, "Bruno", True); wait_out(a, "Caio", True)
        s = tx(a)
        assert s["on"] and s["codec"] and s["w"] > 0 and s["h"] > 0 and s["w"] % 2 == 0 and s["h"] % 2 == 0, s
        assert video_senders(a) == 0, s["out"]
        ib, ic = inn(b, "Ana"), inn(c, "Ana")
        assert ib["tx"] and ib["frames"] > 3 and ib["vw"] == s["w"] and ib["vh"] == s["h"], (ib, s)
        assert ic["tx"] and ic["frames"] > 3 and ic["vw"] == s["w"], (ic, s)
        print(f"ok 1: um codificador ({s['codec']}, placa={s['hw']}, {s['w']}x{s['h']}) para Bruno e Caio; 0 codificações pelo método antigo")
        # 2) os dois recebem os MESMOS quadros (mesma contagem e mesmos bytes, uma codificação só)
        a.wait_for_timeout(3000)
        s = tx(a); ob, oc = out(a, "Bruno"), out(a, "Caio")
        assert s["frames"] > 20, s
        assert abs(ob["frames"] - oc["frames"]) <= 2 and abs(ob["bytes"] - oc["bytes"]) < max(ob["bytes"], 1) * 0.1, (ob, oc)
        gb, gc = kbps(b, "Ana", "got", 2000), kbps(c, "Ana", "got", 2000)
        assert gb > 100 and gc > 100, (gb, gc)
        print(f"ok 2: mesmos quadros para os dois ({ob['frames']} e {oc['frames']}); chegam {gb:.0f} e {gc:.0f} kb/s; {s['fps']} fps codificados")
        st = a.locator(".tile-stats").inner_text().lower()
        assert "2 pessoas assistindo" in st and f"{s['w']}×{s['h']}" in st, st
        assert "fps" in b.locator(".tile-stats").inner_text().lower(), b.locator(".tile-stats").inner_text()
        print("ok 3: números na tela de quem compartilha e de quem assiste:", st)
        T.shot(b, "s3007_1_bruno_assiste")
        # 4) Dani = versão antiga (sem o método novo): recebe pelo método antigo; Bruno e Caio seguem no novo
        d = T.page(br, "Dani"); d.add_init_script("try { localStorage.setItem('bagrenation:txoff', '1'); } catch (e) {}")
        T.enter(d, base, "Dani")
        T.playing(d)
        wait_out(a, "Dani", False)
        assert not inn(d, "Ana")["tx"] and kbps(d, "Ana", "got", 2000) > 100
        assert out(a, "Bruno")["tx"] and out(a, "Caio")["tx"] and video_senders(a) == 1, tx(a)["out"]
        T.playing(b)
        print("ok 4: Dani (sem o método novo) assiste pelo antigo; Bruno e Caio seguem no codificador único")
        # 5) rede de Bruno não acompanha -> só ele volta ao método antigo, sem parar de ver
        a.evaluate("() => window.BAGRENATION.txBad('Bruno', 'slow')")
        wait_out(a, "Bruno", False)
        b.wait_for_function("() => { const i = window.BAGRENATION.tx().in.find(x => x.name === 'Ana'); return i && !i.tx; }", timeout=20000)
        T.playing(b)
        assert kbps(b, "Ana", "got", 2000) > 100 and out(a, "Caio")["tx"]
        T.playing(c)
        print("ok 5: Bruno caiu para o método antigo e segue vendo; Caio segue no novo")
        # 6) parar de assistir / voltar a assistir pelo método novo (Caio)
        c.click(".tile .js-unwatch")
        expect(c.locator(".tile")).to_have_count(0)
        a.wait_for_function("() => !window.BAGRENATION.tx().out.find(x => x.name === 'Caio')", timeout=15000)
        T.row(c, "Ana").locator(".wbtn").click()
        T.playing(c); wait_out(a, "Caio", True)
        print("ok 6: Caio parou de assistir (nada mais é enviado a ele) e voltou pelo método novo")
        # 7) Ana para: some para todos e o codificador desliga; compartilha de novo: Bruno volta ao método novo
        a.click("#shareBtn")
        for pg in (b, c, d): expect(pg.locator(".tile")).to_have_count(0)
        s = tx(a)
        assert not s["on"] and not s["out"], s
        a.click("#shareBtn")
        T.playing(b); T.playing(c); T.playing(d)
        wait_out(a, "Bruno", True); wait_out(a, "Caio", True); wait_out(a, "Dani", False)
        print("ok 7: parou (codificador desligado) e compartilhou de novo: Bruno e Caio no novo, Dani no antigo")
        # 8) a voz segue intacta
        T.hears(b, "Ana"); T.hears(a, "Bruno"); T.hears(d, "Ana")
        print("ok 8: voz intacta")
        T.shot(a, "s3007_2_ana_numeros")
        assert not T.errors, "erros de console:\n" + "\n".join(T.errors)
        print("TX OK, 8 etapas, 0 erro de console")

if __name__ == "__main__":
    shots = pathlib.Path(sys.argv[2]) if len(sys.argv) > 2 else None
    if len(sys.argv) > 1 and sys.argv[1].startswith("http"): run(sys.argv[1], shots)
    else:
        h = functools.partial(type("Q", (http.server.SimpleHTTPRequestHandler,), {"log_message": lambda *a: None}), directory=str(T.ROOT))
        srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), h); threading.Thread(target=srv.serve_forever, daemon=True).start()
        run(f"http://127.0.0.1:{srv.server_address[1]}/", shots)
