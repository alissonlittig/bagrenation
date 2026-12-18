"""S-3121 (2.1.3): foto do chat aberta no visualizador: no MEIO da tela, na proporção dela (retrato e paisagem), fundo
escuro, fecha tocando fora e com Esc. Celular (390x844, toque, igual à WebView do Android) e PC (1366x768 e 1920x1080).
Usa o botão de foto de verdade (mediaEl do app.js) e serve as imagens no lugar do servidor (nada sai para a internet).
Uso: python tests/test_s3121_foto.py [pasta_prints] [--css arquivo.css]   (--css = testar outra folha, ex.: a de antes)"""
import io
import pathlib
import re
import sys

from PIL import Image, ImageDraw
from playwright.sync_api import sync_playwright

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import test_app as A  # noqa: E402

args = [x for x in sys.argv[1:]]
CSS = None
if "--css" in args:
    i = args.index("--css")
    CSS = pathlib.Path(args[i + 1]).read_bytes()
    del args[i:i + 2]
SHOTS = pathlib.Path(args[0]) if args else None
TOL = 3  # px


def png(w, h, cor):
    im = Image.new("RGB", (w, h), cor)
    d = ImageDraw.Draw(im)
    d.rectangle([0, 0, w - 1, h - 1], outline=(255, 255, 255), width=8)
    d.line([0, 0, w, h], fill=(255, 255, 255), width=6)
    d.line([0, h, w, 0], fill=(255, 255, 255), width=6)
    b = io.BytesIO()
    im.save(b, "PNG")
    return b.getvalue()


IMGS = {"retrato": (600, 1200, png(600, 1200, (200, 60, 120))), "paisagem": (1600, 900, png(1600, 900, (40, 120, 200)))}
TELAS = [("celular", 390, 844, True), ("pc", 1366, 768, False), ("pc_grande", 1920, 1080, False)]


def main():
    base = A.serve()
    falhas = []
    with sync_playwright() as p:
        br = p.chromium.launch(channel="chrome")
        for nome, vw, vh, mob in TELAS:
            ctx = br.new_context(viewport={"width": vw, "height": vh}, is_mobile=mob, has_touch=mob, device_scale_factor=2 if mob else 1)
            pg = ctx.new_page()
            # nada vai ao servidor de verdade (sem resposta dele o app não fecha os diálogos com a tela de convite no meio do teste)
            pg.route(re.compile(r"^https?://[^/]*workers\.dev/.*"), lambda r: r.abort())
            pg.route(re.compile(r".*/m/(retrato|paisagem)(\?.*)?$"), lambda r: r.fulfill(status=200, content_type="image/png", body=IMGS[re.search(r"/m/(\w+)", r.request.url).group(1)][2]))
            if CSS:
                pg.route(re.compile(r".*/style\.css(\?.*)?$"), lambda r: r.fulfill(status=200, content_type="text/css", body=CSS))
            pg.route_web_socket(re.compile(r".*"), lambda ws: None)  # o chat nunca conecta de verdade
            pg.goto(base)
            A.wait(pg, "!!(window.BAGRENATION && window.BAGRENATION.mediaEl)", 20000)
            pg.evaluate("() => { for (const d of document.querySelectorAll('dialog[open]')) d.close(); }")
            for chave, (iw, ih, _) in IMGS.items():
                pg.evaluate("""([id, w, h]) => { document.querySelectorAll('.t3121').forEach((x) => x.remove());
                    const lk = document.getElementById('lock'); if (lk) lk.hidden = true; // tela de convite (sem servidor no teste)
                    for (const d of document.querySelectorAll('dialog[open]')) d.close();
                    const el = window.BAGRENATION.mediaEl({ id, mime: 'image/png', w, h, name: id + '.png' });
                    el.classList.add('t3121'); el.style.cssText += ';position:fixed;left:8px;top:8px;width:120px;z-index:99999';
                    document.body.append(el); }""", [chave, iw, ih])
                btn = pg.locator(".t3121 .msg-img")
                (btn.tap() if mob else btn.click())
                A.wait(pg, "document.querySelector('#viewDlg').open && document.querySelector('#viewImg').complete && document.querySelector('#viewImg').naturalWidth > 0 && document.querySelector('#viewImg').getBoundingClientRect().height > 0", 10000)
                pg.wait_for_timeout(150)
                r = pg.evaluate("""() => { const i = document.querySelector('#viewImg'), b = i.getBoundingClientRect(), d = document.querySelector('#viewDlg').getBoundingClientRect();
                    const px = getComputedStyle(document.querySelector('#viewDlg')).backgroundColor;
                    return { x: b.left, y: b.top, w: b.width, h: b.height, nw: i.naturalWidth, nh: i.naturalHeight, dw: d.width, dh: d.height, bg: px, vw: innerWidth, vh: innerHeight }; }""")
                cx, cy = r["x"] + r["w"] / 2, r["y"] + r["h"] / 2
                prop, prop0 = r["w"] / max(r["h"], 0.01), r["nw"] / max(r["nh"], 1)
                rgb = [int(v) for v in re.findall(r"[\d.]+", r["bg"])[:3]] if r["bg"] else [255, 255, 255]
                erros = []
                if abs(cx - r["vw"] / 2) > TOL:
                    erros.append(f"fora do meio na horizontal (centro {cx:.0f}, tela {r['vw'] / 2:.0f})")
                if abs(cy - r["vh"] / 2) > r["vh"] * 0.08:
                    erros.append(f"fora do meio na vertical (centro {cy:.0f}, tela {r['vh'] / 2:.0f})")
                if abs(prop - prop0) / prop0 > 0.01:
                    erros.append(f"proporção errada ({r['w']:.0f}x{r['h']:.0f} = {prop:.3f}; a foto é {prop0:.3f})")
                if r["x"] < 0 or r["y"] < 0 or r["x"] + r["w"] > r["vw"] + 0.5 or r["y"] + r["h"] > r["vh"] + 0.5:
                    erros.append("a foto passa da tela")
                if max(r["w"] / r["vw"], r["h"] / r["vh"]) < 0.6:
                    erros.append(f"a foto ficou pequena ({r['w']:.0f}x{r['h']:.0f} numa tela {r['vw']}x{r['vh']})")
                if sum(rgb) > 120:
                    erros.append(f"fundo não é escuro ({r['bg']})")
                if SHOTS:
                    SHOTS.mkdir(parents=True, exist_ok=True)
                    pg.screenshot(path=str(SHOTS / f"s3121_foto_{nome}_{chave}.png"))
                # fecha tocando fora da foto (canto de baixo, no escuro)
                fx, fy = 6, r["vh"] - 6
                (pg.touchscreen.tap(fx, fy) if mob else pg.mouse.click(fx, fy))
                pg.wait_for_timeout(200)
                if pg.evaluate("document.querySelector('#viewDlg').open"):
                    erros.append("tocar fora não fechou")
                    pg.evaluate("document.querySelector('#viewDlg').close()")
                # abre de novo e fecha com Esc
                pg.evaluate("() => { const lk = document.getElementById('lock'); if (lk) lk.hidden = true; }")
                (btn.tap() if mob else btn.click())
                A.wait(pg, "document.querySelector('#viewDlg').open", 5000)
                pg.keyboard.press("Escape")
                pg.wait_for_timeout(200)
                if pg.evaluate("document.querySelector('#viewDlg').open"):
                    erros.append("Esc não fechou")
                    pg.evaluate("document.querySelector('#viewDlg').close()")
                linha = f"{nome} {r['vw']}x{r['vh']} {chave}: foto {r['w']:.0f}x{r['h']:.0f} em ({r['x']:.0f},{r['y']:.0f}), centro {cx:.0f},{cy:.0f}, proporção {prop:.3f}/{prop0:.3f}, fundo {r['bg']}"
                if erros:
                    falhas.append(f"{linha}: {'; '.join(erros)}")
                    print("FALHA:", linha, "->", "; ".join(erros), flush=True)
                else:
                    print("ok:", linha, flush=True)
            ctx.close()
        br.close()
    if falhas:
        print(f"FOTO FALHOU ({len(falhas)})")
        sys.exit(1)
    print("FOTO OK")


if __name__ == "__main__":
    main()
