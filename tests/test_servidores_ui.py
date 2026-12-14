"""S-2918 (1.9.7): servidores na tela, como no Discord. Site local apontando para o Worker de TESTE (tests/site_teste.py).

Prova: na tela de convite dá para criar o próprio servidor; o criador entra como dono, com o servidor no trilho da
esquerda (marcado) e o nome no topo; o dono gera o convite; outra pessoa entra pelo link e vê a conversa; o dono cria um
2º servidor e troca entre os dois pelo trilho (a conversa de um não aparece no outro, nem para quem só está no 1º);
expulsar tira a pessoa na hora e o servidor sai da lista dela; celular: o trilho vem dentro da gaveta da esquerda.
Uso:  python tests/site_teste.py 8799   (outro terminal)   e   python tests/test_servidores_ui.py [url_base] [pasta_prints]
"""
import pathlib
import re
import sys

from playwright.sync_api import expect, sync_playwright

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import test_e2e as T  # noqa: E402

BASE = sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:8799/"
SHOTS = pathlib.Path(sys.argv[2] if len(sys.argv) > 2 else "prints_servidores")
SHOTS.mkdir(parents=True, exist_ok=True)
steps = []


def step(s):
    steps.append(s)
    print("ok:", s, flush=True)


def shot(pg, name):
    pg.screenshot(path=str(SHOTS / f"{name}.png"))


def name_in(pg, name):
    expect(pg.locator("#nameDlg")).to_be_visible(timeout=20000)
    pg.fill("#homeName", name)
    pg.click("#nameForm [type=submit]")


def say(pg, text):
    pg.fill("#chatInput", text)
    pg.press("#chatInput", "Enter")
    expect(pg.locator(".msg", has_text=text)).to_be_visible(timeout=15000)


def create(pg, name, from_lock=False):
    pg.click("#lockCreate" if from_lock else "#srvAdd")
    expect(pg.locator("#srvDlg")).to_be_visible()
    pg.fill("#srvName", name)
    with pg.expect_navigation():
        pg.click("#srvNewForm [type=submit]")


def srv_id(pg):
    return pg.evaluate("new URLSearchParams(location.search).get('servidor')")


def main():
    with sync_playwright() as p:
        br = T.launch(p)
        a = br.new_context(viewport={"width": 1440, "height": 900}, permissions=["microphone", "camera"]).new_page()
        a.goto(BASE)
        expect(a.locator("#lock")).to_be_visible(timeout=20000)
        expect(a.locator("#lockCreate")).to_be_visible()
        shot(a, "01_tela_convite_com_criar")
        step("sem convite: a tela de entrar oferece 'Criar o meu servidor'")

        create(a, "Bagres do Fim de Semana", from_lock=True)
        name_in(a, "Ana")
        T.connected(a)
        x = srv_id(a)
        assert re.fullmatch(r"p-[a-z0-9]{16}", x or ""), x
        expect(a.locator("#srvTitle")).to_have_text("Bagres do Fim de Semana")
        expect(a.locator(f'.srv-btn[data-srv="{x}"]')).to_have_attribute("aria-current", "page")
        expect(a.locator("#admBtn")).to_be_visible()
        say(a, "oi do servidor X")
        shot(a, "02_servidor_criado_trilho")
        step(f"criar: Ana entra como dona de {x}; trilho com o servidor marcado; nome no topo; Membros e convite visível")

        a.click("#admBtn")
        expect(a.locator("#admDlg")).to_be_visible()
        expect(a.locator("#admSrv")).to_be_visible()
        a.click("#admInvNew")
        a.click("#admInvNew")
        expect(a.locator("#admInvBox")).to_be_visible(timeout=10000)
        link = a.input_value("#admInvLink")
        assert f"&s={x}" in link and "#convite=" in link, link
        expect(a.locator("#admInvState")).to_have_attribute("data-on", "1")
        expect(a.locator("#admInvOff")).to_be_visible()
        shot(a, "03_membros_convite")
        a.click("#admDlg [value=no]")
        step("convite: a dona gera o link (com o servidor dentro) e vê 'Convite valendo' e 'Revogar convite'")

        b = br.new_context(viewport={"width": 1280, "height": 800}, permissions=["microphone", "camera"]).new_page()
        b.goto(link.replace("https://alissonlittig.github.io/bagrenation/", BASE))
        name_in(b, "Bruno")
        T.connected(b)
        expect(b.locator(".msg", has_text="oi do servidor X")).to_be_visible(timeout=15000)
        expect(b.locator("#srvTitle")).to_have_text("Bagres do Fim de Semana")
        expect(b.locator("#admBtn")).to_be_hidden()
        expect(b.locator("#srvLeave")).to_be_visible()
        shot(b, "04_convidado_entrou")
        step("entrar pelo convite: Bruno abre o link, entra em X, vê a conversa, não é dono e tem 'Sair do servidor'")

        create(a, "Servidor Dois")
        T.connected(a)
        y = srv_id(a)
        assert y != x
        say(a, "segredo do servidor Y")
        expect(a.locator(".srv-list .srv-btn")).to_have_count(2)
        expect(a.locator(".msg", has_text="oi do servidor X")).to_have_count(0)
        b.wait_for_timeout(1500)
        expect(b.locator(".msg", has_text="segredo do servidor Y")).to_have_count(0)
        expect(b.locator(f'.srv-btn[data-srv="{y}"]')).to_have_count(0)
        shot(a, "05_dois_servidores")
        step("2 servidores: Ana cria Y e troca para ele; em Y não aparece a conversa de X; Bruno não vê Y nem a mensagem de Y")

        with a.expect_navigation():
            a.click(f'.srv-btn[data-srv="{x}"]')
        T.connected(a)
        expect(a.locator(".msg", has_text="oi do servidor X")).to_be_visible(timeout=15000)
        expect(a.locator(".msg", has_text="segredo do servidor Y")).to_have_count(0)
        expect(a.locator(f'.srv-btn[data-srv="{x}"]')).to_have_attribute("aria-current", "page")
        step("trocar: Ana volta para X pelo trilho e vê só a conversa de X")

        a.click("#admBtn")
        row = a.locator(".adm-row", has_text="Bruno")
        expect(row).to_be_visible(timeout=10000)
        row.locator("button").click()
        row.locator("button").click()
        expect(b.locator("#lock")).to_be_visible(timeout=15000)
        expect(b.locator("#lockTitle")).to_have_text("Você saiu deste servidor")
        expect(b.locator(f'.srv-btn[data-srv="{x}"]')).to_have_count(0)
        expect(b.locator(".lock-srv")).to_have_count(1)  # atalho para o BAGRENATION
        shot(b, "06_expulso")
        a.click("#admDlg [value=no]")
        step("expulsar: Bruno cai na hora, vê 'Você saiu deste servidor' e X some da lista dele")

        m = br.new_context(viewport={"width": 390, "height": 844}, is_mobile=True, has_touch=True, permissions=["microphone", "camera"]).new_page()
        m.goto(link.replace("https://alissonlittig.github.io/bagrenation/", BASE))
        name_in(m, "Celular")
        T.connected(m)
        m.click("#chanBtn")
        expect(m.locator("#srvRail")).to_be_visible()
        expect(m.locator(f'.srv-btn[data-srv="{x}"]')).to_have_attribute("aria-current", "page")
        m.wait_for_timeout(600)  # a gaveta entra deslizando
        box = m.locator("#srvRail").bounding_box()
        assert box and box["x"] >= 0 and box["width"] >= 60, box
        shot(m, "07_celular_gaveta")
        step("celular 390x844: o trilho de servidores vem dentro da gaveta da esquerda, com o servidor aberto marcado")
        m.close()
        br.close()
    print("RESULTADO", {"rc": 0, "passos": len(steps)})


if __name__ == "__main__":
    main()
