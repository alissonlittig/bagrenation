"""S-2778: site local que fala com o Worker de TESTE (nunca com o de produção), para a regressão e o teste de conexão.

Serve a pasta do site (e o /__tom.wav do app de PC simulado) e troca, em todo .js/.html/.mjs, o endereço do Worker de
produção pelo do Worker de teste (inclusive na CSP do index.html). O código do site não muda.
Publicar o Worker de teste:  cd server && npx wrangler deploy --name bagrenation-chat-teste
Uso:  python tests/site_teste.py [porta] [host_do_worker_de_teste]
      (padrão: porta 8799, bagrenation-chat-teste.alissondelittig.workers.dev); depois rode cada teste com http://127.0.0.1:<porta>/
"""
import functools
import http.server
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import test_s0065_dj as D  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parent.parent
PROD = "bagrenation-chat.alissondelittig.workers.dev"
TEXT = (".js", ".html", ".mjs", ".webmanifest")


def server(port, host):
    tom = D.tone_file()

    class Q(http.server.SimpleHTTPRequestHandler):
        def log_message(self, *a):
            pass

        def end_headers(self):
            self.send_header("Cache-Control", "no-store")
            super().end_headers()

        def translate_path(self, path):
            return str(tom) if path.split("?")[0] == "/__tom.wav" else super().translate_path(path)

        def do_GET(self):
            p = pathlib.Path(self.translate_path(self.path))
            if p.is_dir():
                p = p / "index.html"
            if p.is_file() and p.suffix in TEXT and ROOT in p.resolve().parents:
                body = p.read_bytes().replace(PROD.encode(), host.encode())
                self.send_response(200)
                self.send_header("Content-Type", self.guess_type(str(p)))
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
                return
            return super().do_GET()

    return http.server.ThreadingHTTPServer(("127.0.0.1", port), functools.partial(Q, directory=str(ROOT)))


if __name__ == "__main__":
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 8799
    host = sys.argv[2] if len(sys.argv) > 2 else "bagrenation-chat-teste.alissondelittig.workers.dev"
    assert host != PROD and host.endswith(".workers.dev"), "o site de teste nunca fala com o Worker de produção"
    srv = server(port, host)
    print(f"SITE DE TESTE http://127.0.0.1:{port}/ -> {host}", flush=True)
    srv.serve_forever()
