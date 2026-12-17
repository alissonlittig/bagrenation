"""S-3062 (2.1.1): voz com ping de 1000 ms e pessoa "caindo e voltando" quando alguém transmite a tela.
Causa: a transmissão única (2.0/2.1) manda a tela por canal de dados (SCTP), sem controle por atraso; numa internet
mais fraca ele enche a fila do modem e a voz (mesmo cabo) espera nessa fila. Este teste prova as 4 correções:
 1) a lista de pessoas mostra ping, atraso e a ROTA da voz (direto ou relay) com cor (verde/amarelo/vermelho);
 2) ping subindo (rede entupida, simulada somando 900 ms ao ping que o navegador mede) = a tela corta a taxa em
    segundos e a cor da pessoa fica vermelha; ping normal de volta = a taxa sobe de novo aos poucos;
 3) canal de controle mudo por 30 s (rede cheia) com a voz chegando = a pessoa NÃO sai da call (antes: 20 s e caía);
 4) com TURN no servidor: ping alto na rota direta = a voz troca para o relay (pulado se o servidor não tem TURN).
3 abas: Ana transmite; Bruno e Caio assistem (2 pessoas = transmissão única no navegador).
Uso: python tests/test_s3062_voz.py [url]"""
import functools, http.server, pathlib, re, sys, threading
from playwright.sync_api import sync_playwright, expect
sys.path.insert(0, str(pathlib.Path(__file__).parent))
import test_e2e as T
from test_s3007_tx import tx, wait_out

# Soma window.__rttAdd ms ao ping que o navegador informa (par de candidatos e RTCP), como numa fila de modem cheia.
RTT_FAKE = """() => {
  if (window.__rttWrap) return; window.__rttWrap = 1; window.__rttAdd = 0;
  const og = RTCPeerConnection.prototype.getStats;
  RTCPeerConnection.prototype.getStats = async function (...a) {
    const r = await og.apply(this, a);
    if (!window.__rttAdd) return r;
    const m = new Map(), add = window.__rttAdd / 1000;
    r.forEach((v, k) => {
      if (v.type === 'candidate-pair' && v.currentRoundTripTime !== undefined) v = { ...v, currentRoundTripTime: v.currentRoundTripTime + add };
      else if (v.type === 'remote-inbound-rtp' && v.roundTripTime !== undefined) v = { ...v, roundTripTime: v.roundTripTime + add };
      m.set(k, v);
    });
    return m;
  };
}"""


def run(base):
    T.SHOTS = None
    with sync_playwright() as p:
        br = T.launch(p)
        errs = []
        a = T.page(br, "Ana"); T.enter(a, base, "Ana")
        b = T.page(br, "Bruno"); T.enter(b, base, "Bruno")
        c = T.page(br, "Caio"); T.enter(c, base, "Caio")
        for pg in (a, b, c):
            pg.on("pageerror", lambda e: errs.append(str(e)))
            T.voice_ready(pg, 2)
            pg.evaluate(RTT_FAKE)
        # 1) indicador por pessoa: ping, atraso, rota e cor
        for pg, nm in ((b, "Ana"), (a, "Caio")):
            sub = T.row(pg, nm).locator(".sub")
            expect(sub).to_contain_text(re.compile(r"ping \d+ ms · atraso \d+ ms · (direto|relay)"), timeout=15000)
            expect(T.row(pg, nm)).to_have_attribute("data-net", re.compile(r"^(ok|mid|bad)$"))
        txt = T.row(b, "Ana").locator(".sub").inner_text()
        print(f"ok 1: Bruno vê Ana assim: «{txt}» (cor {T.row(b, 'Ana').get_attribute('data-net')}); dica: {T.row(b, 'Ana').get_attribute('title').splitlines()[-2]}")
        # 2) tela pela transmissão única; ping sobe = taxa cai; ping volta = taxa sobe
        a.click("#shareBtn")
        T.playing(b); T.playing(c)
        wait_out(a, "Bruno", True); wait_out(a, "Caio", True)
        a.wait_for_timeout(5000)
        s0 = tx(a)
        assert not s0["hot"], s0
        r0 = [x["rtt"] for x in s0["out"]]
        a.evaluate("() => { window.__rttAdd = 900; }")
        a.wait_for_function("() => { const s = window.BAGRENATION.tx(); return s.hot && s.k <= 0.5; }", timeout=15000)
        s1 = tx(a)
        expect(T.row(a, "Bruno")).to_have_attribute("data-net", "bad", timeout=10000)
        print(f"ok 2a: ping +900 ms (base {r0} ms -> {[x['rtt'] for x in s1['out']]} ms): taxa da tela {s0['bitrate']/1e6:.1f} -> {s1['bitrate']/1e6:.1f} Mb/s (k {s0['k']:.2f} -> {s1['k']:.2f}); Bruno em vermelho para a Ana")
        a.wait_for_function("() => window.BAGRENATION.tx().k <= 0.16", timeout=20000)
        kmin = tx(a)["k"]
        a.evaluate("() => { window.__rttAdd = 0; }")
        a.wait_for_function("k => { const s = window.BAGRENATION.tx(); return !s.hot && s.k > k * 1.1; }", arg=kmin, timeout=30000)
        s2 = tx(a)
        T.playing(b); T.playing(c)
        print(f"ok 2b: ping normal de volta: k {kmin:.2f} -> {s2['k']:.2f} ({s2['bitrate']/1e6:.1f} Mb/s), Bruno e Caio seguem vendo")
        # 3) canal de controle do Bruno mudo por 30 s, voz chegando: Bruno não sai da call da Ana
        b.evaluate("() => { window.__send = Peer.DataConnection.prototype.send; Peer.DataConnection.prototype.send = function () {}; }")
        a.wait_for_timeout(30000)
        expect(T.row(a, "Bruno")).to_be_visible()
        T.hears(a, "Bruno")
        b.evaluate("() => { Peer.DataConnection.prototype.send = window.__send; }")
        a.wait_for_timeout(6000)
        expect(T.row(a, "Bruno")).to_be_visible()
        print("ok 3: 30 s sem mensagem de controle do Bruno (voz chegando): ele segue na call da Ana e ela o ouve")
        # 4) relay (só com TURN no servidor)
        if a.evaluate("() => Peer.hasTurn()"):
            for pg in (a, b, c): pg.evaluate("() => { window.__rttAdd = 600; }")
            a.wait_for_function("async () => (await window.BAGRENATION.voiceStats()).some(x => /relay/.test(x.route))", timeout=60000)
            print("ok 4: ping alto na rota direta: a voz trocou para o relay")
            for pg in (a, b, c): pg.evaluate("() => { window.__rttAdd = 0; }")
        else:
            print("pulado 4: este servidor não entrega TURN (só STUN); a troca para o relay fica parada")
        a.click("#shareBtn")
        assert not errs, errs
        print("VOZ OK, 0 erro de página")
        br.close()


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1].startswith("http"): run(sys.argv[1])
    else:
        h = functools.partial(type("Q", (http.server.SimpleHTTPRequestHandler,), {"log_message": lambda *a: None}), directory=str(T.ROOT))
        srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), h); threading.Thread(target=srv.serve_forever, daemon=True).start()
        run(f"http://127.0.0.1:{srv.server_address[1]}/")
