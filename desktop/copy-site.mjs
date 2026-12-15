// Copia o site (a mesma pasta publicada no GitHub Pages) para dist/, que vira o conteúdo do app.
// O app não tem cópia própria do código: tudo vem de ../index.html, ../app.js, ../style.css etc.
import { cpSync, rmSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
const root = new URL('../', import.meta.url);
const dist = new URL('./dist/', import.meta.url);
rmSync(dist, { recursive: true, force: true });
mkdirSync(dist);
for (const f of ['index.html', 'app.js', 'signal.js', 'style.css', 'favicon.svg', 'og.png', 'fonts', 'pcm-worklet.js']) {
  cpSync(new URL(f, root), new URL(f, dist), { recursive: true });
}
// No app a página fala com o Tauri por fetch em ipc.localhost: libera só isso na CSP da cópia (o site fica igual).
const html = new URL('index.html', dist);
const page = readFileSync(html, 'utf8');
// Bagre DJ no app (S-1580; streaming no S-2946): o <audio> toca por https://djstream.localhost/<id>, que o próprio app
// atende repassando o áudio do YouTube em pedaços; o site não precisa disso.
const csp = page.replace("connect-src 'self'", "connect-src 'self' ipc: https://ipc.localhost").replace("media-src 'self'", "media-src 'self' https://djstream.localhost http://djstream.localhost");
if (!csp.includes('ipc.localhost') || !csp.includes('djstream.localhost')) throw new Error('copy-site: connect-src ou media-src não encontrado na CSP do index.html');
writeFileSync(html, csp);
// S-2780: app de TESTE (BAGRE_WORKER=<host do Worker de teste>): a cópia fala com o Worker de teste; sem a variável, nada muda.
const test = process.env.BAGRE_WORKER;
if (test) {
  if (!/^[a-z0-9-]+\.[a-z0-9-]+\.workers\.dev$/.test(test)) throw new Error(`copy-site: BAGRE_WORKER inválido: ${test}`);
  for (const f of ['index.html', 'app.js']) {
    const u = new URL(f, dist);
    writeFileSync(u, readFileSync(u, 'utf8').replaceAll('bagrenation-chat.alissondelittig.workers.dev', test));
  }
  console.log(`copy-site: APP DE TESTE -> ${test}`);
}
