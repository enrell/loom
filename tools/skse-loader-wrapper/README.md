# skse-loader-wrapper

Substitui o `skse64_loader.exe` dentro da visão montada do Loom. Ele inicia o loader
real (`skse64_loader_real.exe`, na mesma pasta), espera o `SkyrimSE.exe` que esse loader
abriu e só sai quando o jogo fecha. Assim a pasta `Data` virtual continua montada enquanto
o jogo roda. O executável carrega o recurso de versão do próprio SKSE, porque plugins como
o Improved Camera leem esse recurso para conferir a versão.

Log: `skse_wrapper.log`, ao lado do executável.

Só o fonte fica no git (`wrapper.c`, `version.rc`). Os `.exe` ficam fora: um é o build,
o outro é o loader original do SKSE, que é de terceiros.
