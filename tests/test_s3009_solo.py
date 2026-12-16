"""S-3009 (2.0.0): com UMA pessoa assistindo a tela vai pelo método antigo (o mais leve nesse caso, igual à 1.9.10) e a
transmissão única fica parada (nenhum quadro codificado por ela). Quando a SEGUNDA pessoa chega, as duas passam para a
transmissão única (uma codificação só); quem estava assistindo não fica sem imagem. Se uma sai, a outra segue no novo.
3 abas: Ana compartilha; Bruno assiste sozinho; Caio chega depois.
Uso: python tests/test_s3009_solo.py [url]"""
import functools, http.server, pathlib, sys, threading
from playwright.sync_api import sync_playwright
sys.path.insert(0, str(pathlib.Path(__file__).parent))
import test_e2e as T
from test_s3007_tx import tx, out, inn, kbps, wait_out, video_senders


def run(base):
    T.SHOTS = None
    with sync_playwright() as p:
        br = T.launch(p)
        errs = []
        a = T.page(br, "Ana"); T.enter(a, base, "Ana")
        b = T.page(br, "Bruno"); T.enter(b, base, "Bruno")
        for pg in (a, b):
            pg.on("pageerror", lambda e: errs.append(str(e)))
            T.voice_ready(pg, 1)
        assert tx(a)["send"] and tx(b)["recv"], (tx(a), tx(b))
        # 1) uma pessoa só: método antigo, transmissão única parada
        a.click("#shareBtn")
        T.playing(b)
        wait_out(a, "Bruno", False)
        a.wait_for_timeout(3000)
        s = tx(a)
        assert s["on"] and s["frames"] == 0 and not s["codec"], s
        assert video_senders(a) == 1 and not inn(b, "Ana")["tx"], s["out"]
        assert kbps(b, "Ana", "got", 2000) > 100
        print("ok 1: Bruno sozinho assiste pelo método antigo; a transmissão única não codificou nenhum quadro")
        # 2) chega a segunda pessoa: as duas vão para a transmissão única
        c = T.page(br, "Caio"); T.enter(c, base, "Caio")
        c.on("pageerror", lambda e: errs.append(str(e)))
        T.playing(c)
        wait_out(a, "Caio", True); wait_out(a, "Bruno", True)
        b.wait_for_function("() => { const i = window.BAGRENATION.tx().in.find(x => x.name === 'Ana'); return i && i.tx && i.frames > 3; }", timeout=20000)
        T.playing(b)
        s = tx(a)
        assert video_senders(a) == 0 and s["frames"] > 3 and s["codec"], s
        assert kbps(b, "Ana", "got", 2000) > 100 and kbps(c, "Ana", "got", 2000) > 100
        print(f"ok 2: Caio chegou; Bruno e Caio recebem de um codificador só ({s['codec']}); Bruno segue vendo")
        # 3) Caio sai: Bruno continua no método novo, sem troca
        c.close()
        a.wait_for_function("() => !window.BAGRENATION.tx().out.some(x => x.name === 'Caio')", timeout=20000)
        a.wait_for_timeout(1500)
        assert out(a, "Bruno")["tx"], tx(a)["out"]
        T.playing(b)
        assert kbps(b, "Ana", "got", 2000) > 100
        print("ok 3: Caio saiu; Bruno segue no método novo e vendo")
        # 4) parar e compartilhar de novo com uma pessoa só: volta ao método antigo
        a.click("#shareBtn")
        a.wait_for_function("() => !window.BAGRENATION.tx().on", timeout=10000)
        a.click("#shareBtn")
        T.playing(b)
        wait_out(a, "Bruno", False)
        a.wait_for_timeout(2000)
        assert tx(a)["frames"] == 0, tx(a)
        T.hears(b, "Ana"); T.hears(a, "Bruno")
        print("ok 4: compartilhou de novo com Bruno sozinho: método antigo; voz intacta")
        assert not errs, errs
        print("SOLO OK, 4 etapas, 0 erro de página")
        br.close()


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1].startswith("http"): run(sys.argv[1])
    else:
        h = functools.partial(type("Q", (http.server.SimpleHTTPRequestHandler,), {"log_message": lambda *a: None}), directory=str(T.ROOT))
        srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), h); threading.Thread(target=srv.serve_forever, daemon=True).start()
        run(f"http://127.0.0.1:{srv.server_address[1]}/")
