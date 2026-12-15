// S-2952 (1.9.10): as 3 correções do servidor que vieram da auditoria (D3, D5, D7), provadas no Worker.
//  D3: apagar uma mensagem que cita o arquivo de OUTRA mensagem (ou um avatar) não leva o arquivo junto;
//      o arquivo só sai quando a última mensagem que o usa é apagada.
//  D5: o envio de arquivo conta ANTES de ler o corpo e no máximo 3 corpos são lidos ao mesmo tempo
//      (antes, vários envios grandes juntos passavam todos pelo limite e podiam derrubar o servidor).
//  D7: a lista de vídeos de uma playlist ({ t:'yt', ids }) tem limite próprio de 2 s (antes não tinha nenhum).
// uso: node tests/test_s2952_worker.mjs [base]   (base = Worker de TESTE; nunca rode contra o de produção sem querer)
import crypto from 'node:crypto';

const BASE = process.argv[2] || 'https://bagrenation-chat-teste.alissondelittig.workers.dev';
const ORIGIN = 'https://alissonlittig.github.io';
const UA = 'Mozilla/5.0 (Windows NT 10.0) Chrome/140.0';
const SRV = `teste-w-${crypto.randomBytes(4).toString('hex')}`;
let n = 0;
const ok = (t) => console.log(`ok ${String(++n).padStart(2)}: ${t}`);
const fail = (t) => { console.log(`FALHOU: ${t}`); console.log('RESULTADO', JSON.stringify({ rc: 1, passos: n, srv: SRV, erro: t })); process.exit(1); };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const H = `${BASE}/s/${SRV}`;
const W = `${BASE.replace(/^http/, 'ws')}/s/${SRV}`;

function client(name) {
  const c = { name, got: [], closed: null };
  c.ws = new WebSocket(`${W}/ws`, { headers: { Origin: ORIGIN, 'User-Agent': UA } });
  c.ws.onmessage = (e) => { if (e.data !== 'pong') c.got.push(JSON.parse(e.data)); };
  c.ws.onclose = (e) => { c.closed = e.code; };
  c.ready = new Promise((r) => { c.ws.onopen = () => { c.ws.send(JSON.stringify({ t: 'v' })); c.ws.send(JSON.stringify({ t: 'me', key: crypto.randomBytes(16).toString('hex'), name, av: '', st: 'on' })); r(); }; });
  c.until = async (t, ms = 8000, f = () => true) => { for (let i = 0; i < ms / 100; i++) { const d = c.got.find((x) => x.t === t && f(x)); if (d) return d; await wait(100); } return null; };
  c.send = (o) => c.ws.send(JSON.stringify(o));
  return c;
}
const png = (extra = 0) => Buffer.concat([Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64'), crypto.randomBytes(extra)]);
const up = (body, av = false) => fetch(`${H}/up${av ? '?av=1' : ''}`, { method: 'POST', headers: { Origin: ORIGIN, 'User-Agent': UA, 'Content-Type': 'image/png' }, body });
const there = async (id) => (await fetch(`${H}/m/${id}`, { headers: { Origin: ORIGIN, 'User-Agent': UA } })).status;
const say = async (c, text, media) => { c.send({ t: 'msg', ch: 'chat', name: c.name, av: '', text, media }); const d = await c.until('msg', 8000, (x) => x.m && x.m.text === text); if (!d) fail(`a mensagem "${text}" não voltou`); await wait(700); return d.m; };

const A = client('Alisson'), B = client('Bruno');
await A.ready; await B.ready;
if (!(await A.until('you')) || !(await B.until('you'))) fail(`não entrei no servidor de teste ${SRV}: ${JSON.stringify(A.got).slice(0, 300)}`);

// D3 -------------------------------------------------------------------------------------------------------------------
let r = await up(png());
if (r.status !== 200) fail(`envio simples: ${r.status} ${await r.text()}`);
const f1 = (await r.json()).id;
const m1 = await say(A, 'foto-do-alisson', { id: f1, w: 1, h: 1, name: 'a.png' });
if (!m1.media || m1.media.id !== f1) fail(`a mensagem não levou o arquivo: ${JSON.stringify(m1)}`);
const m2 = await say(B, 'cito-o-arquivo-dele', { id: f1, w: 1, h: 1, name: 'x.png' });
if (!m2.media || m2.media.id !== f1) fail(`a 2ª mensagem não citou o arquivo: ${JSON.stringify(m2)}`);
B.send({ t: 'del', id: m2.id });
if (!(await A.until('del', 8000, (x) => x.id === m2.id))) fail('a mensagem do Bruno não foi apagada');
if ((await there(f1)) !== 200) fail('D3: o Bruno apagou a mensagem DELE e o arquivo do Alisson sumiu');
ok('D3: apagar a mensagem que cita o arquivo de outra pessoa não apaga o arquivo dela');

r = await up(png(), true);
if (r.status !== 200) fail(`envio de avatar: ${r.status} ${await r.text()}`);
const av = (await r.json()).id;
const m3 = await say(B, 'cito-um-avatar', { id: av, w: 1, h: 1, name: 'av.png' });
if (m3.media && m3.media.id === av) {
  B.send({ t: 'del', id: m3.id });
  if (!(await A.until('del', 8000, (x) => x.id === m3.id))) fail('a mensagem com avatar não foi apagada');
  if ((await there(av)) !== 200) fail('D3: apagar uma mensagem que cita um avatar apagou o avatar');
  ok('D3: apagar a mensagem que cita um avatar não apaga o avatar');
} else ok('D3: o servidor nem aceita avatar como arquivo de mensagem');

await wait(400);
A.send({ t: 'del', id: m1.id });
if (!(await B.until('del', 8000, (x) => x.id === m1.id))) fail('a mensagem do Alisson não foi apagada');
const gone = await there(f1);
if (gone !== 404) fail(`D3: a última mensagem que usava o arquivo saiu e o arquivo ficou (${gone})`);
ok('D3: quando a última mensagem que usa o arquivo é apagada, o arquivo sai (como antes)');

// D7 -------------------------------------------------------------------------------------------------------------------
A.send({ t: 'yt', ids: ['aaaaaaaaaaa'], n: 71 });
A.send({ t: 'yt', ids: ['aaaaaaaaaaa'], n: 72 });
const y2 = await A.until('ytres', 15000, (x) => x.n === 72);
const y1 = await A.until('ytres', 15000, (x) => x.n === 71);
if (!y2 || !/uma playlist por vez/.test(y2.err)) fail(`D7: a 2ª lista seguida não foi segurada: ${JSON.stringify(y2)}`);
if (!y1 || /Calma/.test(y1.err)) fail(`D7: a 1ª lista foi segurada: ${JSON.stringify(y1)}`);
await wait(2200);
A.send({ t: 'yt', ids: ['aaaaaaaaaaa'], n: 73 });
const y3 = await A.until('ytres', 15000, (x) => x.n === 73);
if (!y3 || /Calma/.test(y3.err)) fail(`D7: 2 s depois a lista devia passar: ${JSON.stringify(y3)}`);
A.send({ t: 'yt', q: 'x', n: 74 });
const y4 = await A.until('ytres', 15000, (x) => x.n === 74);
if (!y4 || /Calma/.test(y4.err)) fail(`D7: a busca por texto não pode ser segurada pelo relógio da playlist: ${JSON.stringify(y4)}`);
ok('D7: 2 listas de playlist seguidas = a 2ª é segurada; 2 s depois passa; a busca por texto tem relógio próprio');

// D5 -------------------------------------------------------------------------------------------------------------------
const big = png(4 * 1024 * 1024); // 8 envios de 4 MB ao mesmo tempo: no máximo 3 corpos lidos de cada vez
const res = await Promise.all(Array.from({ length: 8 }, () => up(big).then(async (x) => ({ s: x.status, j: await x.json().catch(() => ({})) })).catch((e) => ({ s: 0, j: { error: String(e) } }))));
const okUp = res.filter((x) => x.s === 200), busy = res.filter((x) => x.s === 429 && /ao mesmo tempo/.test(x.j.error || ''));
if (okUp.length + busy.length !== res.length) fail(`D5: resposta inesperada nos envios juntos: ${JSON.stringify(res.map((x) => [x.s, x.j.error]))}`);
if (!okUp.length) fail('D5: nenhum envio passou');
if (!busy.length) fail(`D5: 8 envios de 4 MB juntos e nenhum foi segurado (${okUp.length} passaram)`);
for (const x of okUp) if ((await there(x.j.id)) !== 200) fail(`D5: o arquivo ${x.j.id} foi aceito mas não está lá`);
ok(`D5: 8 envios de 4 MB ao mesmo tempo: ${okUp.length} entraram inteiros e ${busy.length} receberam "tente de novo"`);
r = await up(png());
if (r.status !== 200) fail(`D5: depois da rajada um envio simples devia passar: ${r.status}`);
if (A.closed !== null || B.closed !== null) fail(`D5: a conexão caiu durante os envios (${A.closed}, ${B.closed})`);
ok('D5: depois da rajada o servidor segue de pé (conexões abertas) e aceita envio de novo');
let last = 0, passed = 0;
for (let i = 0; i < 24; i++) { last = (await up(png())).status; if (last === 200) passed++; else break; }
if (last !== 429) fail(`D5: o limite de 20 envios por minuto não segurou (${passed} passaram a mais)`);
ok(`D5: o limite por minuto continua valendo e conta os envios da rajada (mais ${passed} passaram, depois 429)`);

A.ws.close(); B.ws.close();
console.log(`WORKER D3/D5/D7 OK — ${n} passos`);
console.log('RESULTADO', JSON.stringify({ rc: 0, passos: n, srv: SRV }));
process.exit(0);
