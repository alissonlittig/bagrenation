// S-2918 (1.9.7): servidores privados criados por qualquer pessoa. Criar, convidar, entrar pelo convite, revogar, expulsar,
// sair, renomear, apagar e ISOLAMENTO entre servidores (2 servidores ao mesmo tempo: nada de um aparece no outro).
// uso: node tests/test_servidores.mjs [base]   (base = Worker de TESTE; nunca rode contra o de produção sem querer)
import crypto from 'node:crypto';

const BASE = process.argv[2] || 'https://bagrenation-chat-teste.alissondelittig.workers.dev';
const ORIGIN = 'https://alissonlittig.github.io';
const rid = () => `p-${[...crypto.randomBytes(16)].map((b) => 'abcdefghijklmnopqrstuvwxyz0123456789'[b % 36]).join('')}`;
const X = rid(), Y = rid();
let n = 0;
const ok = (t) => console.log(`ok ${String(++n).padStart(2)}: ${t}`);
const fail = (t) => { console.log(`FALHOU: ${t}`); console.log('RESULTADO', JSON.stringify({ rc: 1, passos: n, x: X, y: Y, erro: t })); process.exit(1); };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const H = (s) => `${BASE}/s/${s}`;
const W = (s) => `${BASE.replace(/^http/, 'ws')}/s/${s}`;
const DATA = ['hist', 'members', 'chans', 'mus', 'vct', 'msg', 'pres', 'ok', 'you', 'meta', 'old', 'typing', 'react'];

function client(srv, name, extra = {}, key = crypto.randomBytes(16).toString('hex')) { // conecta, manda 'me' e junta tudo
  const c = { srv, name, key, got: [], closed: null };
  c.ws = new WebSocket(`${W(srv)}/ws`, { headers: { Origin: ORIGIN, 'User-Agent': 'Mozilla/5.0 (Windows NT 10.0) Chrome/140.0' } });
  c.ws.onmessage = (e) => { if (e.data !== 'pong') c.got.push(JSON.parse(e.data)); };
  c.ws.onclose = (e) => { c.closed = e.code; };
  c.ready = new Promise((r) => { c.ws.onopen = () => { c.ws.send(JSON.stringify({ t: 'v' })); c.ws.send(JSON.stringify({ t: 'me', key, name, av: '', st: 'on', ...extra })); r(); }; });
  c.has = (t) => c.got.find((d) => d.t === t);
  c.last = (t) => c.got.filter((d) => d.t === t).pop();
  c.until = async (t, ms = 8000, f = () => true) => { for (let i = 0; i < ms / 100; i++) { const d = c.got.find((x) => x.t === t && f(x)); if (d) return d; await wait(100); } return null; };
  c.send = (o) => c.ws.send(JSON.stringify(o));
  c.text = () => JSON.stringify(c.got);
  c.close = () => { try { c.ws.close(); } catch { /* já fechou */ } };
  return c;
}
const leaks = (c) => c.got.filter((d) => DATA.includes(d.t)).map((d) => d.t);
const all = [];
const mk = (...a) => { const c = client(...a); all.push(c); return c; };

// 1) criar: o 1º com { mk } num servidor 'p-' sem dono vira o dono, com nome e ícone
const icon = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';
const A = mk(X, 'Alisson', { mk: { name: 'Bagres do Fim de Semana', icon } });
await A.ready;
const aok = await A.until('ok');
if (!aok || !aok.owner || !aok.priv || !aok.meta || aok.meta.name !== 'Bagres do Fim de Semana' || aok.meta.icon !== icon) fail(`criar servidor: ${JSON.stringify(aok)}`);
if (!A.has('hist') || !A.has('chans')) fail('o dono não recebeu histórico/canais');
const uidA = A.has('you').uid;
ok(`criar: quem cria vira dono, servidor privado com nome "${aok.meta.name}" e ícone (${X})`);
A.send({ t: 'msg', ch: 'chat', name: 'Alisson', av: '', text: 'segredo-do-X' });
await A.until('msg', 5000, (d) => d.m && d.m.text === 'segredo-do-X');

// 2) 2º servidor em paralelo, de outra pessoa
const C = mk(Y, 'Carol', { mk: { name: 'Servidor da Carol' } });
await C.ready;
const cok = await C.until('ok');
if (!cok || !cok.owner || cok.meta.name !== 'Servidor da Carol' || cok.meta.icon !== '') fail(`2º servidor: ${JSON.stringify(cok)}`);
C.send({ t: 'msg', ch: 'chat', name: 'Carol', av: '', text: 'segredo-do-Y' });
await C.until('msg', 5000, (d) => d.m && d.m.text === 'segredo-do-Y');
ok(`2 servidores ao mesmo tempo: Carol criou o dela (${Y}), sem ícone`);

// 3) sem convite: nada sai; e ninguém "recria" um servidor que já tem dono
const I = mk(X, 'Intruso');
await I.ready;
const il = await I.until('locked');
await wait(600);
if (!il || il.why !== 'need' || leaks(I).length || I.text().includes('segredo')) fail(`sem convite vazou: ${JSON.stringify(I.got)}`);
const J = mk(X, 'Sequestro', { mk: { name: 'Meu agora' } });
await J.ready;
const jl = await J.until('locked');
await wait(600);
if (!jl || leaks(J).length || J.text().includes('segredo')) fail(`recriar servidor com dono devia ser recusado: ${JSON.stringify(J.got)}`);
ok(`sem convite: só 'locked' (${il.why}); tentar "criar" de novo um servidor que já tem dono também é recusado`);

// 4) convidar e entrar pelo convite
A.send({ t: 'adm', op: 'invite' });
const inv = (await A.until('adminv')).tok;
if (!/^[A-Za-z0-9_-]{43}$/.test(inv || '')) fail(`convite inválido: ${inv}`);
const B = mk(X, 'Felipe', { inv });
await B.ready;
const bok = await B.until('ok');
const bh = await B.until('hist');
if (!bok || bok.owner || !bh || !JSON.stringify(bh).includes('segredo-do-X') || bok.meta.name !== 'Bagres do Fim de Semana') fail(`entrar pelo convite: ${JSON.stringify(B.got.map((d) => d.t))}`);
const uidB = B.has('you').uid;
A.got.length = 0;
A.send({ t: 'adm', op: 'list' });
const al = await A.until('admlist');
if (!al || !al.inv || al.uses !== 1 || !al.priv || !al.list.some((m) => m.uid === uidB && m.ok)) fail(`lista do dono depois do convite: ${JSON.stringify(al)}`);
ok(`convite: Felipe entra pelo link, vê o histórico e o nome do servidor; o dono vê "convite valendo, usado ${al.uses} vez" e Felipe na lista`);

// 5) isolamento: convite, sessão e membros de X não valem em Y (e vice-versa)
const BY = mk(Y, 'Felipe', { inv }, B.key);
await BY.ready;
const byl = await BY.until('locked');
await wait(600);
if (!byl || byl.why !== 'bad' || leaks(BY).length || BY.text().includes('segredo')) fail(`convite de X entrou em Y: ${JSON.stringify(BY.got)}`);
const png = Buffer.from('89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c4890000000d49444154789c6360000002000154a24f5d0000000049454e44ae426082', 'hex');
const upY = await fetch(`${H(Y)}/up?u=${C.has('you').uid}&t=${cok.mt}`, { method: 'POST', headers: { Origin: ORIGIN, 'Content-Type': 'image/png' }, body: png });
const midY = (await upY.json()).id;
if (upY.status !== 200 || !midY) fail(`envio de arquivo em Y: ${upY.status}`);
const gXonY = await fetch(`${H(Y)}/m/${midY}?u=${uidB}&t=${bok.mt}`);
const gCY = await fetch(`${H(Y)}/m/${midY}?u=${C.has('you').uid}&t=${cok.mt}`);
const gYinX = await fetch(`${H(X)}/m/${midY}?u=${uidA}&t=${aok.mt}`);
const upX0 = await fetch(`${H(X)}/up?u=${uidA}&t=${cok.mt}`, { method: 'POST', headers: { Origin: ORIGIN, 'Content-Type': 'image/png' }, body: png });
if (gXonY.status !== 403 || gCY.status !== 200 || gYinX.status !== 404 || upX0.status !== 403) fail(`arquivos entre servidores: sessão de X em Y ${gXonY.status}, dona de Y ${gCY.status}, arquivo de Y pedido em X ${gYinX.status}, sessão de Y enviando em X ${upX0.status}`);
const rtcY = await new Promise((r) => { const w = new WebSocket(`${W(Y)}/rtc?u=${uidB}&t=${bok.mt}`, { headers: { Origin: ORIGIN } }); w.onopen = () => { w.close(); r('abriu'); }; w.onerror = () => r('recusou'); });
if (rtcY !== 'recusou') fail(`voz: a sessão de X abriu a sinalização de Y (${rtcY})`);
const memX = (A.last('members') || (await A.until('members')) || { list: [] }).list.map((m) => m.name);
const memY = (C.last('members') || { list: [] }).list.map((m) => m.name);
if (A.text().includes('segredo-do-Y') || B.text().includes('segredo-do-Y') || C.text().includes('segredo-do-X') || memY.includes('Felipe') || memY.includes('Alisson') || memX.includes('Carol'))
  fail(`vazou entre servidores: membros X ${memX} · Y ${memY}`);
ok(`isolamento: convite de X não entra em Y (locked/${byl.why}); sessão de X não abre arquivo (403), não envia (403) nem liga voz em Y; arquivo de Y não existe em X (404); mensagens e membros não cruzam (X ${JSON.stringify(memX)} · Y ${JSON.stringify(memY)})`);

// 6) só o dono administra
B.got.length = 0;
B.send({ t: 'adm', op: 'invite' });
const be = await B.until('err');
if (!be || B.has('adminv')) fail(`não-dono gerou convite: ${JSON.stringify(B.got)}`);
B.send({ t: 'adm', op: 'delete' });
await wait(800);
if (B.closed !== null || A.closed !== null) fail('não-dono apagou o servidor');
ok(`só o dono administra: Felipe tentou gerar convite e apagar ("${be.text}")`);

// 7) renomear e trocar ícone: todo mundo do servidor recebe; Y não
A.send({ t: 'adm', op: 'meta', meta: { name: 'Bagres Renomeados', icon: '' } });
const bm = await B.until('meta');
await wait(500);
if (!bm || bm.meta.name !== 'Bagres Renomeados' || C.has('meta')) fail(`renomear: ${JSON.stringify(bm)} Y recebeu=${!!C.has('meta')}`);
ok('renomear: Felipe recebe o nome novo na hora; o servidor da Carol não recebe nada');

// 8) revogar: o link para de valer e nenhum fica no lugar
A.got.length = 0;
A.send({ t: 'adm', op: 'revoke' });
const ar = await A.until('admlist');
const D = mk(X, 'Depois', { inv });
await D.ready;
const dl = await D.until('locked');
await wait(500);
if (!ar || ar.inv !== false || !dl || dl.why !== 'bad' || leaks(D).length) fail(`revogar: lista ${JSON.stringify(ar && { inv: ar.inv })}, entrou depois=${JSON.stringify(D.got)}`);
ok('revogar: o dono vê "nenhum convite"; quem chega com o link antigo é barrado (locked/bad)');

// 9) expulsar: cai na hora e não volta nem com convite novo
A.send({ t: 'adm', op: 'invite' });
await wait(400);
const inv2 = A.last('adminv').tok;
const E = mk(X, 'Martins', { inv: inv2 });
await E.ready;
const eok = await E.until('ok');
if (!eok) fail('convite novo depois de revogar não entrou');
const uidE = E.has('you').uid;
A.send({ t: 'adm', op: 'kick', uid: uidB });
const kk = await B.until('kicked');
await wait(800);
const B2 = mk(X, 'Felipe', { inv: inv2 }, B.key);
await B2.ready;
const b2l = await B2.until('locked');
await wait(400);
if (!kk || B.closed === null || !b2l || b2l.why !== 'ban' || leaks(B2).length) fail(`expulsar: kicked=${!!kk} closed=${B.closed} volta=${JSON.stringify(B2.got)}`);
const gB = await fetch(`${H(X)}/m/${midY}?u=${uidB}&t=${bok.mt}`);
if (gB.status !== 403) fail(`expulso ainda tem sessão: ${gB.status}`);
ok(`expulsar: Felipe cai na hora (código ${B.closed}) e não volta nem com o convite novo (locked/ban)`);

// 10) sair: o membro sai sozinho; para voltar precisa de convite
E.send({ t: 'leave' });
const el = await E.until('left');
await wait(600);
const E2 = mk(X, 'Martins', {}, E.key);
await E2.ready;
const e2l = await E2.until('locked');
await wait(400);
const memAfter = (A.last('members') || { list: [] }).list.map((m) => m.uid);
if (!el || !e2l || e2l.why !== 'need' || leaks(E2).length || memAfter.includes(uidE)) fail(`sair: left=${!!el} volta=${JSON.stringify(E2.got)} membros=${memAfter}`);
ok('sair: Martins sai, some da lista de membros e só volta com convite (locked/need)');

// 11) apagar: todos saem, nada volta, arquivos somem; o outro servidor segue intacto
const up = await fetch(`${H(X)}/up?u=${uidA}&t=${aok.mt}`, { method: 'POST', headers: { Origin: ORIGIN, 'Content-Type': 'image/png' }, body: png });
const midX = (await up.json()).id;
const E3 = mk(X, 'Martins', { inv: inv2 }, E.key);
await E3.ready;
if (!(await E3.until('ok'))) fail('Martins não voltou com o convite');
A.send({ t: 'adm', op: 'delete' });
const ag = await A.until('locked', 5000, (d) => d.why === 'gone');
const eg = await E3.until('locked', 5000, (d) => d.why === 'gone');
await wait(600);
const A2 = mk(X, 'Alisson', { mk: { name: 'De volta' } }, A.key);
await A2.ready;
const a2l = await A2.until('locked');
await wait(400);
const gX = await fetch(`${H(X)}/m/${midX}?u=${uidA}&t=${aok.mt}`);
const C2 = mk(Y, 'Carol', {}, C.key);
await C2.ready;
const c2h = await C2.until('hist');
if (!ag || !eg || !a2l || a2l.why !== 'gone' || leaks(A2).length || gX.status === 200 || !c2h || !JSON.stringify(c2h).includes('segredo-do-Y'))
  fail(`apagar: dono=${!!ag} membro=${!!eg} volta=${JSON.stringify(A2.got)} arquivo=${gX.status} Y=${!!c2h}`);
ok(`apagar: dono e membros saem (locked/gone), ninguém recria nem volta, o arquivo some (${gX.status}); o servidor da Carol segue com o histórico`);

// 12) servidor que não é 'p-' (como o BAGRENATION): não renomeia nem apaga pelo app
const T = mk(`teste-fech-${crypto.randomBytes(3).toString('hex')}`, 'Dono');
await T.ready;
await T.until('ok');
T.send({ t: 'adm', op: 'meta', meta: { name: 'Outro nome' } });
const te = await T.until('err');
T.got.length = 0;
T.send({ t: 'adm', op: 'delete' });
const te2 = await T.until('err');
if (!te || !te2 || T.closed !== null) fail(`servidor fixo aceitou renomear/apagar: ${JSON.stringify([te, te2])}`);
ok(`servidor fixo (como o BAGRENATION): renomear e apagar recusados ("${te.text}" / "${te2.text}")`);

for (const c of all) c.close();
console.log('RESULTADO', JSON.stringify({ rc: 0, passos: n, x: X, y: Y }));
process.exit(0);
