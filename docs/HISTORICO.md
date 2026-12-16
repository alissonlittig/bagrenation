# BAGRENATION - Histórico

Fonte: `git log` (tags `v1.0.0` a `v1.9.x` no repositório). Antes de 15/11/2026 o projeto era o **Telão** (compartilhamento de tela por link).

## Antes do nome BAGRENATION (13/11/2026)
| Job | O que mudou |
|---|---|
| S-1054 | Telão: compartilhamento de tela por link (WebRTC ponto a ponto), áudio de janela |
| S-1103 | Telão v2: interface tipo app, entrada por ID de 6 caracteres, "Sem Discord" |
| S-1115 | Novo nome **BAGRENATION** e interface de fliperama cyberpunk em pixel art |

## Versões (site + app de PC; a partir da 1.9.0 o Android sai junto)
| Versão | Data | Job | O que mudou |
|---|---|---|---|
| (site) | 13/11/2026 | S-1141, S-1172 | Menos texto de venda; chat de voz em malha WebRTC (Opus 48 kHz estéreo), avatares em pixel art |
| (site) | 13/11/2026 | S-1180, S-1183, S-1184 | Galeria de avatares em abas e rostos estilo anime |
| (site) | 13/11/2026 | S-1202, S-1209, S-1214 | Parar de assistir uma tela e continuar na voz; selo AO VIVO + Assistir |
| 1.0.1 | 14/11/2026 | S-1215 | App para PC (Tauri 2): tecla global de falar/mutar, bandeja, abrir com o Windows, atualização pelo GitHub Releases |
| 1.1.0 | 15/11/2026 | S-1318 | Servidor fixo como no Discord: canal de voz + #chat permanente com imagem, GIF e vídeo |
| 1.1.1 | 15/11/2026 | S-1351 | Modo foco no canal de voz |
| 1.1.2 | 15/11/2026 | S-1354 | Tela inteira sem a voz do BAGRENATION; botão Retrair laterais |
| 1.2.0 | 16/11/2026 | S-1357 | Membros Online/Ausente/Offline, status, "digitando", reagir/responder/copiar/editar/apagar |
| 1.3.0 | 16/11/2026 | S-1363 | Vários canais de texto e voz, volume por pessoa até 200%, qualidade 720p/1080p/fonte e 30/60 fps |
| 1.3.1 | 16/11/2026 | S-1378 | Retrair só o chat; qualquer um cria/renomeia/apaga canal |
| 1.4.0 | 16/11/2026 | S-1382 | Sinalização WebRTC pelo próprio Worker (rota `/rtc`), STUN da Cloudflare e TURN opcional; saiu o PeerJS público |
| 1.4.1 | 16/11/2026 | S-1397 | Avatar próprio (PNG/JPG/WEBP/GIF até 5 MB, recorte com zoom) |
| 1.5.0 | 16/11/2026 | S-1412 | Perfil estilo Discord (Sobre mim, nota privada, membro desde) |
| 1.6.0 | 20/11/2026 | S-1564 | Tela cheia imersiva estilo YouTube; pesquisa do bot de música |
| 1.7.0 | 20/11/2026 | S-1566 | Bagre DJ: música do YouTube sincronizada no canal de voz |
| 1.8.0 | 20/11/2026 | S-1580 | Bagre DJ como bot de Discord: nome ou link (YouTube, Spotify) toca direto; só áudio no app |
| 1.8.1 | 21/11/2026 | S-0033, S-0037 | Comandos com `!` e `/`, Tocando agora, fila paginada, letra, autoplay; testes com 3 clientes |
| 1.8.2 | 22/11/2026 | S-0059 | Bagre DJ fora do chat, link clicável no app de PC, tempo de chamada |
| 1.9.0 | 22/11/2026 | S-0059 | App de PC e APK Android na mesma versão |
| 1.9.1 | 22/11/2026 | S-0065 | Servidor fechado com convite, Membros do dono, Bagre DJ que para de verdade; Worker reconecta conexão aberta antes do portão |
| 1.9.2 | 23/11/2026 | S-0069 | Android se atualiza sozinho; gaveta de canais pela esquerda no celular |
| 1.9.3 | 28/11/2026 | S-0186 | Saiu o botão "Sem Discord" e os avisos de Discord (o grupo não usa mais o Discord); o seletor sempre oferece tela inteira, janela e guia |
| 1.9.4 | 01/12/2026 | S-2528 | Webcam no canal de voz (botão e escolha da câmera): mosaico sem tela, faixa de quadros pequenos com tela; Android pede a permissão só no toque |
| 1.9.5 | 02/12/2026 | S-2553 | Ícone novo (bagre de visor, desenho de um amigo redesenhado em vetor) no Windows (.ico, bandeja, instalador), Android (adaptativo, tema monocromático, barra de status, splash), site/PWA (favicon, ícones) e marca do app. Nada mais mudou. |
| 1.9.6 | 11/12/2026 | S-2777 a S-2873 | Bagre DJ como bot do Discord de verdade: toca 1 vez no app de PC e manda o mesmo som a todos pela call (Opus estéreo 160 kb/s), sem player do YouTube (sem anúncio); volume e mutar só do DJ por pessoa (0% = mudo); sem app de PC no canal, aviso claro; nome, artista e capa do catálogo (Spotify, Apple, Deezer). App de PC aberto com o Windows não rouba mais o teclado (WebView2 sem foco ao nascer); Android não para a tela 2 vezes; capa do Spotify sem bloqueio de CORS no site. Regressão contra um Worker de teste antes de publicar. |
| 1.9.7 | 14/12/2026 | S-2918, S-2919 | Servidores privados: qualquer pessoa cria o seu, com convite por servidor, revogar, sair e apagar; trilho de servidores na lateral. |
| 1.9.8 | 14/12/2026 | S-2943 | Som da tela de volta no app de PC: o seletor do WebView2 158 abre com o som desligado e a captura vinha sem áudio; agora tela inteira (e janela sem o som dela) leva sempre o som do PC sem o BAGRENATION. Bagre DJ: até 3 tentativas por música quando o YouTube recusa por um instante, e o yt-dlp se atualiza todo dia e depois de erro (antes 1 vez por sessão). Teste novo com o app real: tests/test_s2943_som_tela.py (tela e DJ, servidor aberto e privado). |
| 1.9.9 | 15/12/2026 | S-2946 a S-2948 | Bagre DJ em streaming: o app de PC não baixa mais a música inteira; acha o endereço com o yt-dlp e repassa o áudio em pedaços (`dj_prepare` + protocolo `djstream`), som em ~3 s na primeira e menos de 1 s na próxima da fila (já resolvida antes), nada em disco. Tela mais leve: o som do PC vai para a página em pedaços de 60 ms ou mais que a página puxa (antes 50 mensagens por segundo empurradas), teto de envio dividido por quem assiste (3 ou mais sem placa = 30 fps; 5 ou mais = até 720p), relógios visuais parados com o app escondido. Consertos da auditoria: chat que reconecta depois do repouso, fila do microfone, prazo de 25 s na conexão da tela, sair da voz com o seletor aberto, envio em canal fechando. Testes novos `test_s2947_dj_stream.py` e `test_s2947_auditoria.py`. |
| 1.9.10 | 15/12/2026 | S-2948, S-2952 | Tela pela placa de vídeo: ao compartilhar, o app pergunta ao navegador quais codecs a placa codifica (neste notebook: H.264 Main/High pelo D3D12 e VP9 pelo codificador da Intel) e põe esses na frente da oferta; quem assiste sem eles segue no VP8. A placa só codifica largura e altura pares: tamanho ímpar passageiro (rede apertada) sai em software e volta sozinho, sem o app largar a placa. A placa só entra em 1080p ou mais (em 720p30 fica tudo como na 1.9.9) e só uma pessoa por vez recebe por ela (medido no Iris Xe: uma transmissão 1080p60 pela placa gasta metade do processador com a mesma imagem; três ao mesmo tempo a placa não aguenta e a imagem caía para 640x360); as outras seguem no VP8, e com 3 ou mais o envio continua a 30 fps. Teste novo `test_s2948_codec.py`. Servidor (3 defeitos da auditoria, com teste novo `test_s2952_worker.mjs`): apagar uma mensagem que cita o arquivo de outra mensagem ou um avatar não apaga mais o arquivo (só sai quando a última mensagem que o usa é apagada); o envio de arquivo conta antes de ler o corpo e no máximo 3 corpos são lidos ao mesmo tempo (vários envios grandes juntos podiam derrubar o servidor); a lista de vídeos de uma playlist tem limite próprio de 2 s. |
| 2.0.0 | 16/12/2026 | S-3007, S-3009 | Transmissão única da tela: com duas ou mais pessoas assistindo, o app codifica a tela UMA vez (WebCodecs `VideoEncoder`: H.264 pela placa quando há, VP8 no processador como reserva) e manda os mesmos quadros a cada pessoa por um canal de dados WebRTC ponto a ponto (mensagens `tx` na conexão de dados que já existia; o som da tela vai como faixa de áudio na mesma conexão). Com uma pessoa só assistindo fica o método antigo, igual à 1.9.10, porque medido ele é o mais leve nesse caso; a segunda pessoa que chega leva as duas para a transmissão única, e a leitura dos quadros da captura só liga enquanto alguém está nela (ler sem usar custava: 209% contra 112% de um núcleo). Reserva automática para o método antigo: quem não anuncia `tx` (Firefox, Safari, versão antiga, Android enviando), quem responde `no` (sem decodificador, sem imagem em 8 s, erro) e quem acumula fila 4 vezes em 30 s. Desligar num aparelho: `localStorage bagrenation:txoff = 1` ou `?tx=0`. Medido no app de PC (Iris Xe, tela em movimento, % de um núcleo, 1.9.10 → 2.0.0 no mesmo dia): 1080p60 com 3 pessoas 382% a 30 fps → 274% a 54 fps; 720p30 com 3 pessoas 293% → 197%; 1080p60 com 1 pessoa 112% → 119% e 720p30 com 1 pessoa 124% → 119% (mesmo método, diferença de medida). A meta de 3 pessoas pelo custo de 1 (cerca de 130%) não foi alcançada: o envio pelo canal de dados custa por pessoa (a thread de rede do WebRTC foi a 77% de um núcleo com 3). Servidor não mudou. Testes novos `test_s3007_tx.py` e `test_s3009_solo.py`. |

Versões e datas conferidas pelos títulos dos commits; algumas versões intermediárias (1.2.1, 1.9.x de teste) não aparecem como commit próprio.
