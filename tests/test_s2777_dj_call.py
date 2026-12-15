"""S-2777 (1.9.6): o Bagre DJ toca UMA vez e manda o mesmo som para todos pela call (como o bot do Discord), sem anúncio.
3 clientes num servidor de teste (?servidor=teste-s2777-...): Ana como o app de PC (window.__TAURI__ simulado: o comando
dj_prepare/djstream devolvem um tom local no lugar do áudio do YouTube), Bruno no site (1366) e Cris no site do celular
(390x844). Navegador sem som (--mute-audio); o nível é medido no Web Audio de cada um, DEPOIS do volume do DJ.

Confere: nenhum player do YouTube em lugar nenhum | Ana é a fonte e Bruno/Cris ouvem pela call | volume 0% = nível 0
(E3) e o som segue para os outros | mutar só o DJ = 0 | volume da fonte não muda o que os outros ouvem | pausar = silêncio
nos 3 | a fonte sai da call = aviso claro (sem player) | a fonte volta = som volta | !stop = silêncio.
Uso:  python tests/test_s2777_dj_call.py [url_base|local] [pasta_prints]
"""
import pathlib
import secrets
import sys
import time

from playwright.sync_api import sync_playwright

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import test_e2e as T  # noqa: E402
import test_s0065_dj as D  # noqa: E402

SRV = f"teste-s2777-{secrets.token_hex(3)}"
D.SRV = SRV
BUNNY = "https://www.youtube.com/watch?v=aqz-KE-bpKQ"
steps = []
ON = 0.003   # nível RMS acima disso = tem som (o tom do teste dá ~0,05 no volume 70)

FAKE_APP = """
(() => {
  const ok = (v) => Promise.resolve(v);
  window.__auds = [];  // os <audio> da fonte (o test_musica força um desvio neles)
  const A = window.Audio;
  const SD = Object.getOwnPropertyDescriptor(HTMLMediaElement.prototype, 'src');
  window.__djb = {};  // S-2948 (1.9.9, streaming): id -> tom local no lugar de https://djstream.localhost/<id>
  const hook = (x) => Object.defineProperty(x, 'src', { configurable: true, get() { return SD.get.call(x); }, set(v) { const m = /djstream\\.localhost\\/([\\w-]{11})/.exec(String(v)); SD.set.call(x, m && window.__djb[m[1]] ? window.__djb[m[1]] : v); } });
  window.Audio = function (...a) { const x = new A(...a); hook(x); window.__auds.push(x); return x; };
  window.Audio.prototype = A.prototype;
  window.__TAURI__ = {
    // vídeo que não existe: o yt-dlp real responde 'Video unavailable' (o test_musica usa o id aaaaaaaaaaa)
    core: { invoke: (cmd, args) => cmd === 'dj_prepare' ? ((args || {}).id === 'aaaaaaaaaaa' ? Promise.reject('ERROR: [youtube] aaaaaaaaaaa: Video unavailable') : fetch(window.__TONE).then((r) => r.arrayBuffer()).then((buf) => { window.__djb[(args || {}).id] = URL.createObjectURL(new Blob([buf], { type: 'audio/wav' })); return null; }))
                      : cmd === 'dj_audio' ? Promise.reject('a 1.9.6 não usa mais o endereço direto')
                      : cmd === 'is_visible' ? ok(true) : ok(null),
            Channel: class { constructor() { this.onmessage = null; } } },
    event: { listen: () => ok(() => {}) },
    opener: { openUrl: () => ok() },
    app: { getVersion: () => ok('teste') },
  };
})();
"""


def step(t):
    steps.append(t)
    print(f"ok {len(steps):2d}: {t}", flush=True)


def dj(pg):
    return pg.evaluate("() => BAGRENATION.dj()")


def lv(pg):
    return dj(pg)["lv"]


def wait(pg, label, fn, timeout=40):
    end = time.time() + timeout
    last = None
    while time.time() < end:
        d = dj(pg)
        last = {k: d.get(k) for k in ("lv", "host", "me", "id", "paused", "vol", "mute", "err", "loading", "iframes")}
        if fn(d):
            return d
        pg.wait_for_timeout(300)
    raise AssertionError(f"{label}: {last}")


def hearing(d):
    v = d["lv"]
    return v and v.get("src") is not None and v["src"] > ON and v["out"] is not None and v["out"] > ON


def silent_out(d):
    v = d["lv"]
    return v and v.get("out") is not None and v["out"] == 0


def no_player(pg, n):
    k = pg.evaluate("() => document.querySelectorAll('iframe[src*=\"player.html\"]:not(.dj-probe), iframe[src*=\"youtube.com/embed\"], iframe[src*=\"youtube.com\"]').length")
    assert k == 0, f"{n}: {k} player(s) do YouTube na página"


def set_vol(pg, v):
    pg.evaluate("v => { const r = document.getElementById('djVol'); r.value = String(v); r.dispatchEvent(new Event('input', { bubbles: true })); }", v)


def run(base, shots):
    url = f"{base}?servidor={SRV}"
    D.TONE["url"] = f"{base}__tom.wav"
    with sync_playwright() as p:
        T.launch(p).close()
        wav = pathlib.Path(D.tempfile.gettempdir()) / "bagrenation_mic_falso.wav"
        br = p.chromium.launch(args=["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream", f"--use-file-for-fake-audio-capture={wav}",
                                     "--autoplay-policy=no-user-gesture-required", "--mute-audio"])

        def enter(name, app, viewport=None):
            pg = D.page(br, name, False, viewport)
            if app:
                pg.add_init_script(f"window.__TONE = {D.TONE['url']!r};")
                pg.add_init_script(FAKE_APP)
            pg.goto(url)
            pg.fill("#homeName", name)
            pg.click("#nameForm [type=submit]")
            T.connected(pg)
            T.join_voice(pg)
            return pg

        ana = enter("Ana", True)
        bruno = enter("Bruno", False)
        cris = enter("Cris", False, {"width": 390, "height": 844})
        todos = [("Ana", ana), ("Bruno", bruno), ("Cris", cris)]
        ouv = [("Bruno", bruno), ("Cris", cris)]
        step(f"3 clientes no canal de voz de {SRV}: Ana = app de PC (fonte), Bruno site 1366, Cris site 390x844")

        D.say(bruno, f"!p {BUNNY}")  # quem pede não precisa ser a fonte
        a = wait(ana, "Ana devia tocar como fonte", lambda d: d["lv"]["role"] == "anfitriao" and hearing(d))
        for n, pg in ouv:
            d = wait(pg, f"{n} devia ouvir o DJ pela call", lambda d: d["lv"]["role"] == "ouvinte" and hearing(d))
            assert d["host"] == a["me"], f"{n} ouvindo outra fonte: {d['host']} x {a['me']}"
            assert d["aud"] is False, f"{n} tocando sozinho"
        for n, pg in todos:
            no_player(pg, n)
        step(f"!p do Bruno: a Ana (app de PC) toca 1 vez e manda; Bruno e Cris ouvem pela call (nível {lv(bruno)['out']:.3f} / {lv(cris)['out']:.3f}); 0 player do YouTube nos 3")

        set_vol(bruno, 0)
        d = wait(bruno, "Bruno com volume 0% devia ficar em silêncio", lambda d: silent_out(d) and d["lv"]["src"] > ON, timeout=10)
        bruno.wait_for_timeout(1500)
        for _ in range(5):
            v = lv(bruno)
            assert v["out"] == 0, f"Bruno 0%: saiu som {v}"
            bruno.wait_for_timeout(200)
        wait(cris, "Cris segue ouvindo com o Bruno em 0%", hearing, timeout=8)
        wait(ana, "Ana segue tocando com o Bruno em 0%", hearing, timeout=8)
        step(f"E3: volume do DJ em 0% no Bruno = nível medido 0 (5 medidas em 1 s; chega {v['src']:.3f} e sai 0); Ana e Cris seguem ouvindo")

        set_vol(ana, 0)
        wait(ana, "Ana (fonte) com volume 0% devia ficar em silêncio", lambda d: silent_out(d) and d["lv"]["src"] > ON, timeout=10)
        wait(cris, "Cris devia continuar ouvindo com a fonte em 0%", hearing, timeout=8)
        step("volume 0% na própria fonte (Ana) = silêncio só para ela; a Cris continua ouvindo (o volume é de cada um)")
        set_vol(ana, 70)
        set_vol(bruno, 70)
        wait(bruno, "Bruno voltou a 70%", hearing, timeout=10)

        cris.evaluate("() => document.getElementById('djMute').click()")
        wait(cris, "Cris com o DJ mutado devia ficar em silêncio", silent_out, timeout=8)
        wait(bruno, "Bruno segue ouvindo com a Cris muda", hearing, timeout=8)
        cris.evaluate("() => document.getElementById('djMute').click()")
        wait(cris, "Cris desmutou e devia ouvir", hearing, timeout=8)
        step("mutar só o DJ (Cris) = nível 0 só nela; desmutar volta o som")

        D.say(ana, "!pause")
        for n, pg in todos:
            wait(pg, f"{n} devia ficar em silêncio na pausa", lambda d: d["paused"] and d["lv"]["src"] is not None and d["lv"]["src"] < ON, timeout=15)
        D.say(cris, "!resume")
        for n, pg in todos:
            wait(pg, f"{n} devia voltar a ouvir", hearing, timeout=20)
        step("!pause da Ana silencia os 3; !resume da Cris volta o som nos 3")

        D.leave_voice(ana)
        for n, pg in ouv:
            d = wait(pg, f"{n} sem fonte devia mostrar o aviso", lambda d: not d["host"] and (d["lv"]["role"] == ""), timeout=15)
            note = pg.evaluate("() => { const n = document.getElementById('djNote'); return n.hidden ? '' : n.textContent; }")
            assert "app de PC" in note, f"{n}: aviso não apareceu ({note!r})"
            no_player(pg, n)
        step("a Ana (única com app de PC) saiu da call: Bruno e Cris veem 'Ninguém neste canal está com o app de PC aberto...' e nenhum player do YouTube abre")
        if shots:
            T.SHOTS = pathlib.Path(shots)
            T.shot(cris, "s2777_01_sem_app_de_pc_cris")

        T.join_voice(ana)
        wait(ana, "Ana voltou e devia tocar de novo", lambda d: d["lv"]["role"] == "anfitriao" and hearing(d), timeout=40)
        for n, pg in ouv:
            wait(pg, f"{n} devia voltar a ouvir", hearing, timeout=30)
        step("a Ana voltou: ela toca de novo do ponto do canal e Bruno e Cris voltam a ouvir")
        if shots:
            T.shot(bruno, "s2777_02_ouvindo_bruno")
            T.shot(cris, "s2777_03_ouvindo_cris")

        D.say(bruno, "!stop")
        for n, pg in todos:
            wait(pg, f"{n} devia ficar em silêncio depois do !stop", lambda d: d["id"] is None and (d["lv"]["src"] is None or d["lv"]["src"] < ON), timeout=15)
            no_player(pg, n)
        step("!stop do Bruno: silêncio nos 3")
        br.close()


if __name__ == "__main__":
    base = sys.argv[1] if len(sys.argv) > 1 and sys.argv[1] != "local" else None
    shots = sys.argv[2] if len(sys.argv) > 2 else None
    base = base or D.site_server()
    try:
        run(base, shots)
    except Exception as e:  # noqa: BLE001
        print(f"FALHOU no passo {len(steps) + 1}: {e}", flush=True)
        print("RESULTADO", {"rc": 1, "passos": len(steps), "erro": str(e)[:400]})
        sys.exit(1)
    bad = [e for e in D.errors if "ERR_BLOCKED_BY_CLIENT" not in e]
    print("\n".join(bad[:10]))
    print(f"S2777 DJ NA CALL OK ({len(steps)} passos), {len(bad)} erro(s) de console")
    print("RESULTADO", {"rc": 0 if not bad else 1, "passos": len(steps), "erros_console": len(bad)})
    sys.exit(0 if not bad else 1)
