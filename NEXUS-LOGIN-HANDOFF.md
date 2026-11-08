# Handoff — `loom nexus login`

Estado em 2026-10-22. Continuar daqui.

## Objetivo

`loom nexus login`: entrar no Nexus Mods por um navegador real e salvar a sessão
(cookies + user agent), para downloads funcionarem sem o app desktop. Mais tarde
o pedido virou **login automático**: o comando espera o formulário aparecer, o
usuário entra, e a sessão é capturada sozinha quando o request de login responde
com sucesso — sem clicar em nada no terminal.

## Commits já prontos

| Commit | O quê |
|---|---|
| `3570246` | `feat: loom nexus login` — CDP client (`nexus/cdp.rs`), fluxo (`nexus/login.rs`), comando CLI, ferramenta `loom_nexus_login`, `nexus_status` sem falso positivo |
| `0765679` | `fix: a sign-in is not a session cookie, and no clearance is not a failure` |

Ambos com fmt/clippy (`-D warnings`) e 117 testes passando.

## SEM COMMIT — e o último nem compila

working tree tem alterações em `crates/loom-core/src/nexus/cdp.rs` e `.../login.rs`:

1. **Detecção por eventos de rede.** `Cdp` agora acumula os eventos que o
   navegador empurra (`take_events`) e rastreia `requestId → (método, url)`
   (`remember_request`, `request_of`). O sinal de login passou a ser um **POST**
   numa URL de sign-in com status 2xx/3xx — carregar a página também é um 200 na
   mesma URL, então o método é que separa as duas coisas.
2. **Espera pelo formulário** (`form_ready`) antes de avisar o usuário.
3. **Heartbeat com diagnóstico** (`wait_described` + `where_it_is`): a cada 30 s
   mostra a URL e os cookies do navegador. `LOOM_LOG_NETWORK=1` loga as respostas
   de sign-in com método e status.
4. **`account_signed_in`** — verificação na página da conta
   (`https://users.nexusmods.com/account/security`). **Istó foi escrito por último
   e NÃO foi compilado nem testado** — o `cargo fmt`/`clippy` foi interrompido.
   Comece por `cargo clippy --workspace --all-targets -- -D warnings`.

## O problema real, ainda aberto

**Nesta máquina o Edge entra sozinho na conta, mesmo num perfil novo.**

Um `loom nexus login` sem ninguém digitar nada salvou sessão com `user_id 303768060`
(`user_type: supporter`), idêntica à do usuário. Os dois sinais de detecção
disparam sem login:

- `POST` numa URL de sign_in — ainda não se sabe qual é; rodar com
  `LOOM_LOG_NETWORK=1` e olhar.
- "a página saiu do formulário" — a página de login redireciona porque já está
  autenticada.

Descartado: Edge não relança em background (verificado: `msedge: 0` 12 s depois do
`taskkill`), o perfil é realmente novo (`loom-login-892`, 90 MB), e `%TEMP%` está
certo (nada foi parar em `C:\`).

Por isso `account_signed_in` é a verificação que importa: só a página da conta
distingue uma conta de uma sessão anônima — que o site também emite. Ainda falta
**testar o caminho negativo**: `loom nexus login --timeout 30` sem ninguém entrar
deve falhar com "the browser is not signed in", e não salvar sessão.

## Bugs já encontrados e corrigidos (não repita)

1. **`nexusmods_session` não prova login** — o site entrega esse cookie a
   visitantes anônimos.
2. **`Runtime.evaluate` aninha duas vezes**: a resposta é
   `result.result.value`. Ler `value` no envelope dá `None` e a página parece
   ilegível. Por isso `Cdp::eval` desembrulha e devolve o `result` interno.
3. **`cf_clearance` só é emitido quando há desafio**, e um navegador real em perfil
   limpo nunca é desafiado. O botão da GUI esperava por ele e por isso falhava
   sempre. Não trate a ausência como erro.
4. **Erros do CDP eram engolidos**: navegador fechado parecia navegador lento e o
   comando queimava o timeout em silêncio. Agora conta falhas e aborta.
5. `Runtime.enable` é necessário para o contexto de execução existir.

## Como compilar e instalar (a parte que sempre quebra)

O servidor MCP é **`loom-desktop.exe`**, não `loom.exe` — só recompilar o CLI
deixa a ferramenta nova invisível para os agentes.

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cd ~/projects/loom

# git do Windows precisa disso para o install.ps1:
git.exe config --global --add safe.directory "//wsl.localhost/archlinux/home/lain/projects/loom"
git.exe config --global --add safe.directory "//wsl.localhost/archlinux/home/lain/projects/openvfs"

./scripts/build-windows.sh --install     # recompila OS DOIS binários e instala
```

O `git.exe config --global --add safe.directory` já se perde sozinho; se o
`install.ps1` reclamar de "dubious ownership", refaça.

Depois de instalar, **o servidor MCP precisa reiniciar** para ver a ferramenta
nova. O Claude Code não reconecta sozinho: mate `loom-desktop.exe mcp` e
reinicie o cliente.

## O que falta

1. Compilar e testar `account_signed_in` (acima).
2. **Testar o caminho negativo** — sem login, deve falhar e não salvar.
3. Descobrir qual `POST` casa com `is_sign_in_url` no carregamento, e estreitar
   o padrão (hoje `sign_in`, `signin`, `/auth/`, `/login`).
4. Testar `loom_nexus_login` pelo MCP (depende de reiniciar o servidor).
5. Testar a delegação pelo WSL: `loom nexus login` no WSL chama o `loom.exe`,
   porque a porta CDP do Edge só escuta no loopback do Windows (testado: o WSL
   alcança `172.19.192.1`, mas não `127.0.0.1` nem `10.255.255.254`, e o Edge não
   escuta no adaptador do WSL).
6. **Fora do escopo até aqui:** a GUI continua com o `nexus_capture_session`
   antigo, que ainda exige `cf_clearance` e ainda trata `nexusmods_session`
   como login. Dá para fazer a GUI chamar o caminho novo.

## Não mexer

Há trabalho **de outra sessão** sem commit no mesmo repo — suporte ao DeepSeek
Harness (`crates/loom-core/src/agents.rs`, `crates/loom-core/src/agents/`),
`plugins/skyrimse/loom-plugin.toml` (pasta GOG), `scripts/build-windows.sh`
(`tauri/custom-protocol`), `apps/desktop/mock/fixtures.json` e um trecho do
`README.md`. Não commitar junto.