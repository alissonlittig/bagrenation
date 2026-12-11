"""S-2778: conexão estável. 3 clientes no canal de voz por N minutos (padrão 10), com o Bagre DJ tocando (Ana = app de PC
simulado, a fonte; Bruno e Cris ouvem pela call), sem nenhuma queda.

Origem: em 10/12/2026 22:31 o Alisson disse que "a conexão do BAGRENATION tá caindo direto". Este teste roda ANTES de
publicar, contra o Worker de TESTE (tests/site_teste.py), nunca contra o de produção.
Conta como queda: WebSocket do chat ou da sinalização que fecha sem a página pedir, RTCPeerConnection (voz ou DJ) que vai
para 'disconnected'/'failed'/'closed' sem a página fechar, status do app que sai de 'ok', ou voz que para de chegar.
A cada 15 s confere: os 3 com o status ok, cada um com 2 conexões de voz com ping, o som de voz de cada um chegando nos
outros e o som do DJ chegando no Bruno e na Cris.
Uso:  python tests/test_conexao_estavel.py <url_base> [minutos] [saida.json]
"""
import json
import pathlib
import secrets
import sys
import tempfile
import time

from playwright.sync_api import sync_playwright

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import test_e2e as T  # noqa: E402
import test_s0065_dj as D  # noqa: E402
import test_s2777_dj_call as C  # noqa: E402

SRV = f"teste-con-{secrets.token_hex(3)}"
BUNNY = "https://www.youtube.com/watch?v=aqz-KE-bpKQ"

WATCH = """
(() => {
  const log = window.__conlog = [];
  const now = () => Math.round(performance.now());
  const W = window.WebSocket;
  window.WebSocket = function (url, ...rest) {
    const ws = new W(url, ...rest);
    const u = String(url).replace(/\\?.*$/, '').replace(/^wss?:\\/\\/[^/]+/, '');
    let mine = false;
    const close = ws.close.bind(ws);
    ws.close = (...a) => { mine = true; return close(...a); };
    ws.addEventListener('open', () => log.push({ t: now(), k: 'ws-open', u }));
    ws.addEventListener('close', (e) => log.push({ t: now(), k: mine ? 'ws-close-pedido' : 'ws-caiu', u, code: e.code, why: e.reason }));
    return ws;
  };
  window.WebSocket.prototype = W.prototype;
  for (const k of ['CONNECTING', 'OPEN', 'CLOSING', 'CLOSED']) window.WebSocket[k] = W[k];
  const P = window.RTCPeerConnection;
  let n = 0;
  window.RTCPeerConnection = function (...a) {
    const pc = new P(...a);
    const id = ++n;
    let mine = false;
    const close = pc.close.bind(pc);
    pc.close = () => { mine = true; return close(); };
    pc.addEventListener('connectionstatechange', () => {
      const s = pc.connectionState;
      if (s === 'connected') log.push({ t: now(), k: 'pc-ok', id });
      else if (['disconnected', 'failed'].includes(s) || (s === 'closed' && !mine)) log.push({ t: now(), k: 'pc-caiu', id, s });
    });
    return pc;
  };
  window.RTCPeerConnection.prototype = P.prototype;
  window.RTCPeerConnection.generateCertificate = P.generateCertificate;
})();
"""


def main(base, minutes, out):
    url = f"{base}?servidor={SRV}"
    D.TONE["url"] = f"{base}__tom.wav"
    res = {"servidor": SRV, "base": base, "minutos": minutes, "amostras": [], "quedas": [], "ok": False}
    with sync_playwright() as p:
        T.launch(p).close()
        wav = pathlib.Path(tempfile.gettempdir()) / "bagrenation_mic_falso.wav"
        br = p.chromium.launch(args=["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream", f"--use-file-for-fake-audio-capture={wav}",
                                     "--autoplay-policy=no-user-gesture-required", "--mute-audio"])
        pages = {}
        for name, app, vp in (("Ana", True, None), ("Bruno", False, None), ("Cris", False, {"width": 390, "height": 844})):
            pg = D.page(br, name, False, vp)
            pg.add_init_script(WATCH)
            if app:
                pg.add_init_script(f"window.__TONE = {D.TONE['url']!r};")
                pg.add_init_script(C.FAKE_APP)
            pg.goto(url)
            pg.fill("#homeName", name)
            pg.click("#nameForm [type=submit]")
            T.connected(pg)
            T.join_voice(pg)
            pages[name] = pg
        for pg in pages.values():
            T.voice_ready(pg, 2)
        D.say(pages["Bruno"], f"!p {BUNNY}")
        for n in ("Bruno", "Cris"):
            C.wait(pages[n], f"{n} ouvindo o DJ", C.hearing, timeout=60)
        print(f"3 clientes no canal de voz de {SRV}, voz ligada entre os 3 e o DJ tocando (Ana = fonte)", flush=True)
        marks = {n: len(pg.evaluate("() => window.__conlog")) for n, pg in pages.items()}  # o que veio antes do começo não conta
        t0 = time.time()
        end = t0 + minutes * 60
        while time.time() < end:
            pages["Ana"].wait_for_timeout(15000)
            row = {"s": round(time.time() - t0)}
            for n, pg in pages.items():
                st = pg.evaluate("() => document.getElementById('status').dataset.state")
                vs = pg.evaluate("async () => (await window.BAGRENATION.voiceStats()).map((x) => ({ n: x.name, rtt: x.rttMs, lv: x.audioLevelIn }))")
                d = pg.evaluate("() => BAGRENATION.dj()")
                lv = d.get("lv") or {}
                row[n] = {"status": st, "voz": vs, "dj": {"papel": lv.get("role"), "chega": lv.get("src"), "sai": lv.get("out")}}
                if st != "ok":
                    res["quedas"].append({"s": row["s"], "quem": n, "k": "status", "v": st})
                if len(vs) != 2 or any(x["rtt"] is None for x in vs):
                    res["quedas"].append({"s": row["s"], "quem": n, "k": "voz-conexoes", "v": vs})
                if any((x["lv"] or 0) <= 0.01 for x in vs):
                    res["quedas"].append({"s": row["s"], "quem": n, "k": "voz-sem-som", "v": vs})
                if n != "Ana" and not ((lv.get("src") or 0) > C.ON and (lv.get("out") or 0) > C.ON):
                    res["quedas"].append({"s": row["s"], "quem": n, "k": "dj-sem-som", "v": lv})
            res["amostras"].append(row)
            print(f"{row['s']:4d} s: " + " | ".join(f"{n} {row[n]['status']} voz {len(row[n]['voz'])} dj {row[n]['dj']['papel']}" for n in pages), flush=True)
        for n, pg in pages.items():
            log = pg.evaluate("() => window.__conlog")[marks[n]:]
            res["quedas"] += [{"quem": n, **x} for x in log if x["k"] in ("ws-caiu", "pc-caiu")]
            res.setdefault("eventos", {})[n] = log
        br.close()
    res["ok"] = not res["quedas"]
    pathlib.Path(out).write_text(json.dumps(res, ensure_ascii=False, indent=1), encoding="utf-8")
    print(f"CONEXAO {'ESTAVEL' if res['ok'] else 'CAIU'}: {minutes} min, {len(res['amostras'])} amostras, {len(res['quedas'])} queda(s)")
    for q in res["quedas"][:15]:
        print("QUEDA", json.dumps(q, ensure_ascii=False)[:300])
    print("RESULTADO", json.dumps({"rc": 0 if res["ok"] else 1, "minutos": minutes, "amostras": len(res["amostras"]), "quedas": len(res["quedas"])}))
    sys.exit(0 if res["ok"] else 1)


if __name__ == "__main__":
    main(sys.argv[1], float(sys.argv[2]) if len(sys.argv) > 2 else 10, sys.argv[3] if len(sys.argv) > 3 else "conexao_estavel.json")
