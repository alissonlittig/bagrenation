"""Liga o TURN (relay de reserva) do BAGRENATION no Worker de produção (S-3062, 2.1.1).
O Worker (server/worker.js, ice()) só entrega TURN quando existem os secrets TURN_KEY_ID e TURN_KEY_API_TOKEN; sem eles
a voz e a tela são só P2P direto. A chave é do Cloudflare Realtime (grátis até 1.000 GB/mês, somando SFU e TURN):
painel do Cloudflare > Realtime > TURN Server > Create (o login do wrangler não tem a permissão Realtime: a API
responde 403). Guarde o id e o segredo num arquivo JSON fora do repo: {"id": "...", "secret": "..."}.
Uso: python tools/turn_ligar.py <arquivo.json>      (nunca imprime o segredo)
Confere: `npx wrangler secret list` com os 2 nomes. Os apps 2.1.1 já usam o relay como reserva e trocam a voz para
ele quando o ping direto passa de 300 ms. Desligar: `npx wrangler secret delete TURN_KEY_ID` (e o outro)."""
import json, pathlib, subprocess, sys

SERVER = pathlib.Path(__file__).resolve().parents[1] / "server"


def fim(ok, **kw):
    print("RESULTADO", json.dumps({"ok": ok, **kw}, ensure_ascii=False))
    sys.exit(0 if ok else 1)


def main():
    if len(sys.argv) != 2: fim(False, erro="uso: turn_ligar.py <arquivo.json com id e secret>")
    j = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
    if not j.get("id") or not j.get("secret"): fim(False, erro="o arquivo precisa de id e secret")
    for nome, valor in (("TURN_KEY_ID", j["id"]), ("TURN_KEY_API_TOKEN", j["secret"])):
        r = subprocess.run(["npx.cmd", "wrangler", "secret", "put", nome], cwd=SERVER, input=valor, text=True, capture_output=True)
        if r.returncode: fim(False, erro=f"secret put {nome} falhou", rc=r.returncode, saida=r.stderr[-400:])
    r = subprocess.run(["npx.cmd", "wrangler", "secret", "list"], cwd=SERVER, text=True, capture_output=True)
    nomes = [s.get("name") for s in json.loads(r.stdout[r.stdout.index("["):])] if "[" in r.stdout else []
    ok = "TURN_KEY_ID" in nomes and "TURN_KEY_API_TOKEN" in nomes
    fim(ok, secrets=nomes)


if __name__ == "__main__":
    main()
