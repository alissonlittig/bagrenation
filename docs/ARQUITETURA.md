# BAGRENATION - Arquitetura

Uma interface só (site) empacotada em 3 formas: **site** (GitHub Pages), **app de Windows** (Tauri 2) e **app Android** (Capacitor). Um servidor de chat/estado único na Cloudflare. Voz e tela vão direto entre os participantes (WebRTC).

## Stack
- Front-end: HTML + CSS + JavaScript puro, sem framework nem bundler (`index.html`, `app.js` ~4,2 mil linhas, `style.css`, `signal.js`, `pcm-worklet.js`, `player.html`/`player.js`).
- Servidor: **Cloudflare Worker + Durable Object com SQLite** (`server/worker.js`, `wrangler.toml`; plano grátis, sem banco externo).
- Mídia ao vivo: **WebRTC** em malha (voz Opus 48 kHz estéreo; tela e som da tela em conexões separadas). Tela (2.0.0): com duas ou mais pessoas assistindo, **transmissão única** = uma codificação só (WebCodecs, placa de vídeo quando há) e os mesmos quadros para todas por canal de dados WebRTC ponto a ponto; com uma pessoa só, ou com quem não sabe receber assim, o método antigo (faixa de vídeo do WebRTC, uma codificação por pessoa). Tela no app de PC (2.1.0): captura e codificação **nativas** em Rust (`natcap.rs`: Windows Graphics Capture -> Video Processor NV12 -> H.264 de hardware por Media Foundation), a página só repassa os quadros prontos pela transmissão única, até com 1 pessoa; reserva = caminho da 2.0. STUN da Cloudflare; TURN do Cloudflare Realtime opcional (credencial curta gerada no Worker; em 16/12/2026 a produção NÃO tem os secrets, então tudo é P2P direto). 2.1.1: a tela por canal de dados tem freio pelo ping (`txGuard`), a lista mostra ping e rota (direto/relay) da voz por pessoa e, com TURN, a voz troca para o relay quando o ping direto passa de 300 ms. 2.1.2: sem a moldura amarela da captura: Windows 11/20348+ pede "sem moldura"; Windows 10 comum captura a tela inteira pela Duplicação da Área de Trabalho (DXGI, cursor desenhado no app; volta sozinha à captura de sempre se falhar); janela no Windows 10 continua com moldura.
- App de PC: **Tauri 2** + WebView2 (Rust, `desktop/src-tauri`).
- App Android: **Capacitor 8** (`mobile/`), Java nativo.

## Pastas

| Caminho | Papel |
|---|---|
| `index.html`, `app.js`, `style.css`, `signal.js`, `pcm-worklet.js` | O site inteiro; a mesma cópia vai para os apps no build (não existe segunda cópia do código) |
| `player.html`, `player.js` | Antigo player do YouTube do DJ; desde a 1.9.6 não toca nada (versões antigas que o abrirem ficam em silêncio, sem anúncio) |
| `server/worker.js` | Worker + classe `Server` (Durable Object): chat, mídia, membros, canais, música, portão de convite |
| `desktop/` | App Windows. `copy-site.mjs` copia o site para `dist/` (ajusta a CSP); `src-tauri/src/main.rs` (tecla global, bandeja, atualização), `sysaudio.rs` (som do PC sem o próprio app), `djaudio.rs` (áudio do Bagre DJ com yt-dlp) |
| `mobile/` | App Android. `montar.mjs` copia o site para `www/` e injeta `mobile.js`; `android/.../*.java`: `BagrePlugin`, `CallService`, `TelaServer` (tela do Android por WebSocket local), `Atualizador`, `AtualizaJob`, `AtualizaRecebe`, `MainActivity` |
| `tests/` | Testes de ponta a ponta (Playwright/Python e Node): voz, chat, canais, membros, DJ, Spotify, portão, app real |
| `tools/` | `release.py` (publica Windows + Android), `build_desktop.sh`, `pixel.py` (avatares) |
| `ANALISE.md`, `PESQUISA_BOT_MUSICA.md` | Estudos de apoio |

## Fluxo de dados
1. **Entrada:** `?servidor=` escolhe o servidor (padrão `bagrenation`; os testes usam outro). O convite chega no link `#convite=<token>` ou colado na tela; o Worker guarda só o **hash** do convite (`kv 'inv'`), libera o aparelho por uid (tabela `gate`) e permite banir (derruba as conexões). O dono (`kv 'owners'`) vê membros e gera convites.
2. **Chat/estado:** o navegador abre um WebSocket em `/s/<servidor>/ws`. O Durable Object mantém tudo em SQLite: `msgs`, `media` + `chunks` (imagem/GIF/vídeo até 25 MB, em pedaços), `members`, `chans`, `music`, `spq` (fila do DJ), `musseen`, `kv`, `vcall`, `gate`. Rotas: `ws`, `rtc`, `up`, `del`, `adm`, `m/<id>`.
3. **Sinalização WebRTC:** rota `/rtc` do mesmo Worker (`signal.js`), no lugar de serviço público.
4. **Voz e tela:** ponto a ponto, criptografados, sem passar pelo servidor. Ping/atraso medidos com `getStats`.
5. **Bagre DJ:** o estado (fila, posição, pausa) fica no Durable Object. Desde a 1.9.6 a música toca UMA vez: a fonte é o app de PC de menor id no canal de voz (anuncia `djh` no hello), que toca em streaming desde a 1.9.9: o `yt-dlp` (release oficial, SHA-256 conferido) só acha o endereço direto do áudio (comando `dj_prepare`, guardado 3 h na memória) e o `<audio>` toca por `djstream.localhost/<id>`, um protocolo do app que repassa o áudio do YouTube por faixa de bytes, sem gravar em disco (até a 1.9.8 baixava o arquivo inteiro com `dj_bytes`); o som entra no Web Audio e manda a trilha a cada ouvinte numa RTCPeerConnection própria (mensagens `djx`, Opus estéreo 160 kb/s). Cada ouvinte toca por um ganho próprio (volume do DJ, mutar só o DJ, ensurdecer). Nenhum aparelho usa o player do YouTube (era ele que tocava anúncio); sem app de PC no canal aparece um aviso. Busca sem chave (ou YouTube Data API com o secret `YT_KEY`); nome, artista e capa vêm do catálogo (iTunes; Deezer quando o iTunes não responde; Spotify nos links); letra pelo LRCLIB; playlists do Spotify viram faixas do YouTube (o Spotify é só catálogo: o áudio dele tem DRM e os termos proíbem retransmitir).
   Teste antes de publicar: Worker de teste `npx wrangler deploy --name bagrenation-chat-teste` + `python tests/site_teste.py` (site local apontando para ele); a produção só é publicada no fim, com a sala vazia.
6. **App de PC:** `main.rs` registra comandos (`set_keys`, `tray_state`, `notify`, `autostart`, `fullscreen`, `idle_secs`, `sys_audio_start/stop`, `dj_audio`), gancho global de teclado/mouse que só observa a tecla, bandeja, abrir com o Windows.
7. **App Android:** captura de tela via serviço em primeiro plano; a imagem chega à página por WebSocket local `127.0.0.1` com senha de uso único.

## Serviços externos (sem segredo)
- Cloudflare Workers / Durable Objects (`bagrenation-chat`, `workers.dev`), Cloudflare STUN e Realtime TURN (opcional).
- GitHub Pages (site) e GitHub Releases `alissonlittig/bagrenation` (instaladores, `latest.json`, APK, `SHA256SUMS.txt`).
- YouTube (player/busca), iTunes (título e artista oficiais), LRCLIB (letras), `yt-dlp` (release oficial no GitHub).

## Segredos do Worker (nomes, sem valores)
`ADMIN_KEY` (rota `/adm`), `YT_KEY` (opcional), `TURN_KEY_ID` e `TURN_KEY_API_TOKEN` (opcionais).
