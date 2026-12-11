"""S-2780: câmera (webcam) no canal de voz com 3 clientes (Ana e Bruno no PC, Cris no celular 390x844), servidor de teste.

Prova (câmera falsa do Chromium): Ana liga a câmera e vê a própria prévia; Bruno e Cris recebem o vídeo dela (quadro com
imagem de verdade, videoWidth > 0); Bruno liga também e os 3 veem as 2 câmeras; Ana desliga e o quadro dela some nos
outros; Bruno sai da voz e a câmera dele some para os outros; 0 erro de console.
Uso:  python tests/test_camera.py <url_base> [pasta_prints]
"""
import pathlib
import secrets
import sys
import tempfile

from playwright.sync_api import sync_playwright

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import test_e2e as T  # noqa: E402
import test_musica as M  # noqa: E402

SRV = f"teste-cam-{secrets.token_hex(3)}"
M.SRV = SRV

# quadros de câmera com imagem: [eu?, tem imagem?] de cada quadro do #camList
CAMS = """() => [...document.querySelectorAll('#camList > li, #camList > .cam')].map((el) => {
  const v = el.querySelector('video');
  return { me: el.classList.contains('is-me'), pic: !!(v && v.videoWidth > 0 && !v.paused), name: (el.querySelector('.cam-name') || {}).textContent || '' };
})"""


def cams(pg):
    return pg.evaluate(CAMS)


def wait_cams(pg, mine, others, label, timeout=30000):
    pg.wait_for_function(f"([m, o]) => {{ const l = ({CAMS})(); return l.filter((x) => x.me && x.pic).length === m && l.filter((x) => !x.me && x.pic).length === o && l.length === m + o; }}",
                         arg=[mine, others], timeout=timeout)
    M.step(f"{label}: {cams(pg)}")


def cam_toggle(pg):
    pg.click("#camBtn")
    if pg.locator("#camDlg").is_visible():  # 1ª vez no app de PC pergunta; no site não
        pg.click("#camDlg button[value=yes]")


def run(base, shots):
    url = f"{base}?servidor={SRV}"
    with sync_playwright() as p:
        T.launch(p).close()  # cria o microfone falso
        wav = pathlib.Path(tempfile.gettempdir()) / "bagrenation_mic_falso.wav"
        br = p.chromium.launch(args=["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream", f"--use-file-for-fake-audio-capture={wav}", "--mute-audio"])
        a = M.enter(br, url, "Ana")
        b = M.enter(br, url, "Bruno")
        c = M.enter(br, url, "Cris", viewport={"width": 390, "height": 844})
        for pg in (a, b, c):
            T.join_voice(pg)
        for pg in (a, b, c):
            T.voice_ready(pg, 2)
        M.step("3 clientes no canal de voz, voz ligada entre os 3")

        cam_toggle(a)
        a.wait_for_function("() => document.getElementById('camBtn').getAttribute('aria-pressed') === 'true'", timeout=15000)
        wait_cams(a, 1, 0, "Ana liga a câmera e vê a própria prévia")
        wait_cams(b, 0, 1, "Bruno recebe a câmera da Ana")
        wait_cams(c, 0, 1, "Cris (celular) recebe a câmera da Ana")
        if shots:
            shots.mkdir(parents=True, exist_ok=True)
            b.screenshot(path=str(shots / "cam_1_bruno_ve_ana.png"))
            c.screenshot(path=str(shots / "cam_2_cris_ve_ana.png"))

        cam_toggle(b)
        wait_cams(b, 1, 1, "Bruno liga também: vê a dele e a da Ana")
        wait_cams(a, 1, 1, "Ana vê a dela e a do Bruno")
        wait_cams(c, 0, 2, "Cris vê as 2 câmeras")
        if shots:
            a.screenshot(path=str(shots / "cam_3_ana_2_cameras.png"))

        cam_toggle(a)
        a.wait_for_function("() => document.getElementById('camBtn').getAttribute('aria-pressed') === 'false'", timeout=15000)
        wait_cams(a, 0, 1, "Ana desliga: a prévia dela some, segue vendo o Bruno")
        wait_cams(b, 1, 0, "Bruno: a câmera da Ana some")
        wait_cams(c, 0, 1, "Cris: a câmera da Ana some")

        b.click("#leaveBtn")
        wait_cams(a, 0, 0, "Bruno sai da voz: a câmera dele some para a Ana")
        wait_cams(c, 0, 0, "e para a Cris")
        br.close()
    errs = [e for e in M.errors if "favicon" not in e]
    assert not errs, "erros de console:\n" + "\n".join(errs)
    print(f"CAMERA OK ({len(M.steps)} passos), 0 erro de console, servidor de teste {SRV}")


if __name__ == "__main__":
    shots = pathlib.Path(sys.argv[2]) if len(sys.argv) > 2 else None
    T.SHOTS = shots
    run(sys.argv[1], shots)
