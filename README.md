# wwie

[![CI](https://github.com/vde-maga/wwie/actions/workflows/ci.yml/badge.svg)](https://github.com/vde-maga/wwie/actions/workflows/ci.yml)

**A que horas termina o filme?**

`wwie` lê um MKV ou MP4 diretamente — sem `ffmpeg`, sem `ffprobe`, sem
descodificar vídeo — e diz a que horas a sessão acaba. Melhor ainda: deteta onde
começam os créditos e se há uma cena depois deles, para saberes exatamente
quanto podes saltar.

```
$ wwie Interstellar.mkv --start 21:00
Interstellar.mkv
  duração      2h 49m 02s
  início       21:00
  fim          23:49
  créditos     23:41  (capítulo, 8m 04s)
  fim útil     23:41
```

Quando o filme tem uma cena pós-créditos, ela aparece com hora e duração, para
saberes até onde vale a pena saltar:

```
$ wwie filme.mkv --start 21:00
filme.mkv
  duração      2h 08m 00s
  início       21:00
  fim          23:08
  créditos     23:00  (estimado, 7m 30s, ±30s)
  pós-créditos 23:06  (estimado, 1m 20s) — salta os créditos até aqui
```

## Porquê mais um?

Porque `mediainfo` diz a duração mas não a hora, o `ffprobe` obriga a instalar
meio mundo, e nenhum dos dois responde à pergunta que interessa: *«a que horas
posso ir dormir?»*.

O `wwie` é um único binário Rust, sem dependências externas em runtime, que:

- lê os metadados do container em milissegundos (com `SeekHead`/`moov`, sem
  varrer o ficheiro todo);
- usa capítulos quando existem, e uma heurística de bitrate quando não existem;
- mostra também cenas pós-créditos, com início e duração;
- sabe lidar com sessões contínuas (vários episódios seguidos) e com a passagem
  da meia-noite;
- imprime em pt-PT, com horas a 24h, e distingue sempre **capítulo** de
  **estimado** (com margem quando a estimativa é frágil).

## Instalar

### Com Nix (flake)

```sh
# correr sem instalar
nix run github:vde-maga/wwie -- filme.mkv

# instalar no perfil
nix profile install github:vde-maga/wwie
```

Ou a partir de um clone local:

```sh
git clone https://github.com/vde-maga/wwie
cd wwie
nix run . -- filme.mkv
```

Há também um `devShell` com o toolchain:

```sh
nix develop
```

### Sem Nix

Precisas de Rust estável (2021 edition):

```sh
cargo build --release
install -Dm755 target/release/wwie ~/.local/bin/wwie
```

Um alias mais descritivo também serve:

```sh
alias quando=wwie
```

## Uso

```
wwie [OPÇÕES] <FICHEIRO>...
```

| Opção | Efeito |
| --- | --- |
| `--pos, -p <TEMPO>` | Já viste este tempo do primeiro ficheiro (`12:30`, `1:02:30`, `45m`) |
| `--start, -s <HORA>` | Hora de início (`20:15`); por omissão, agora |
| `--credits <MODO>` | `both` (omissão), `ignore` (só até aos créditos) ou `only` |
| `--credits-start <TEMPO>` | Início dos créditos à mão, para todos os ficheiros |
| `--exact` | Mostrar segundos nas horas |
| `--json` | Saída JSON, para scripts |
| `--no-scan` | Não analisar o vídeo; usar só capítulos e cache |
| `--rescan` | Ignorar a cache e voltar a analisar |
| `--explain` | Mostrar o perfil de bitrate usado na estimativa |
| `--no-post-credits` | Não procurar cenas depois dos créditos |
| `--strict` | Sair com código 2 se os créditos forem desconhecidos ou pouco fiáveis |
| `--clear-cache` | Apagar a cache de estimativas |

Tempos aceites: `12:30` (mm:ss), `1:02:30` (h:mm:ss), `45m`, `90s`, `45`.
Horas: `20:15` ou `20h15`. As horas são arredondadas **para cima** ao minuto;
`--exact` mostra os segundos.

Códigos de saída: `0` tudo certo; `1` um ficheiro falhou (o lote continua);
`2` `--strict` e a estimativa não é fiável.

### Exemplos

```sh
wwie filme.mkv                          # começa agora
wwie filme.mkv --pos 12:30              # já viste 12m30s
wwie filme.mkv --start 20:15            # vais começar às 20:15
wwie ep1.mkv ep2.mkv                    # sessão contínua (binge)
wwie filme.mkv --credits ignore         # contar só até aos créditos
wwie filme.mkv --credits only           # só o início dos créditos
wwie filme.mkv --json | jq .files[0].end
```

Com `--pos` dentro dos créditos, o programa avisa em vez de inventar horários:

```
Legally.Blonde.2001.mkv
  duração      1h 36m 01s
  início       21:00
  fim          21:03
  (já estás nos créditos — faltam 3m 01s)
```

## Como é que ele sabe onde estão os créditos?

Por ordem de confiança:

1. **Capítulos nomeados** — `Credits`, `End Credits`, `Créditos`, `Générique`,
   `Abspann`, `Titoli di coda`… Procurados apenas na segunda metade do ficheiro,
   para não apanhar os créditos iniciais. É exato e instantâneo. Cartões como
   `Fim` ou `The End` **não** contam como início de créditos.
2. **Capítulo genérico + bitrate** — se a fronteira do último capítulo cai
   exatamente onde o vídeo «desliga» (caso típico de capítulos chamados só
   `Chapter 08`), usa-se essa fronteira. Fonte: `capítulo + bitrate`.
3. **Perfil de bitrate** (estimado) — nos últimos ~20 % do ficheiro mede-se o
   tamanho de cada frame de vídeo. Procura-se um **degrau**: uma entrada quase
   preta e, a partir daí, um nível claramente abaixo do resto do filme. Texto a
   rolar comprime melhor do que imagem real, mas há créditos com texto denso ou
   cartões gráficos que chegam ao nível do filme; esses trechos são tolerados
   desde que fiquem dentro do débito habitual do próprio filme. É isso que
   permite acertar em créditos com gráficos claros e tolerar um logotipo de
   canal pelo meio.

A confiança é indicada na própria linha: `exato` para capítulos manuais e
nomeados, `alta` quando a queda é forte e o patamar estável, `baixa` quando é
preciso desconfiar. Nas estimativas fracas aparece uma margem (`±1m 30s`).

### Cenas pós-créditos

Depois de encontrar os créditos, o `wwie` olha para o fim do ficheiro à procura
de um trecho de imagem que se distinga dos créditos. Aceita os dois sentidos:
uma cena mais «cheia» do que os créditos (o caso habitual) ou uma cena mais
escura, desde que tenha imagem (não seja simplesmente preto) e entre por corte.
Em MKV com legendas, quando o débito de imagem não chega para separar a cena do
texto dos créditos, usa-se a lacuna de legendas: durante os créditos não há
diálogo e o primeiro evento depois da lacuna marca o recomeço da cena. Capítulos
chamados `Post-Credits`, `Mid-Credits` ou `Cena pós-créditos` mandam sobre a
heurística.

A linha `pós-créditos` mostra quando começa e quanto dura; `fim útil` é o último
instante que vale a pena ver (o fim da cena, ou o início dos créditos quando não
há cena). Quando coincide com o `fim`, a linha é omitida.

O resultado fica em cache (`~/.cache/wwie/credits.json`, indexado por caminho,
tamanho e mtime), por isso só a primeira análise é que lê o ficheiro. A cache é
invalidada sempre que a heurística muda; `--clear-cache` apaga-a à mão.

### Corrigir à mão

Um sidecar ao lado do filme manda sobre tudo:

```json
// Interstellar.mkv.wwie.json
{ "credits_start": 9300 }
```

Ou, para uma execução única:

```sh
wwie filme.mkv --credits-start 2:35:00
```

## Limitações

- Assume reprodução contínua. Pausas, buffering e trailers desviam o horário;
  corrige com `--pos`.
- A estimativa por bitrate é heurística: um filme que termine com uma longa
  cena escura pode enganar. Ficheiros com capítulos nomeados não têm esse
  problema. Créditos que começam com cartões gráficos muito claros podem ser
  detetados só quando entra o texto a rolar (a margem cobre o desvio).
  `--explain` mostra exatamente o que foi medido.
- A deteção de cenas pós-créditos também é heurística. Um logotipo final com
  imagem de conteúdo pode ser confundido com uma cena; nesse caso a linha
  desaparece com `--no-post-credits`. A via das legendas só existe em MKV com
  uma pista de legendas.
- MP4 fragmentado (DASH) não guarda os tamanhos das amostras no `moov`; nesses
  ficheiros só funciona a via dos capítulos.
- Sem suporte para DVD/ISO ou legendas externas — só o que está dentro do
  container.

## Desenvolvimento

```sh
nix develop        # shell com cargo, rustc, rustfmt e clippy
cargo test
cargo build --release
```

Estrutura:

| Ficheiro | Responsabilidade |
| --- | --- |
| `src/mkv.rs` | EBML/Matroska: `Info`, `Tracks`, `Chapters`, `Cues`, blocos |
| `src/mp4.rs` | ISO-BMFF: `mvhd`, `chpl`, `stsz`/`stts` |
| `src/credits.rs` | Capítulos nomeados + heurística de bitrate |
| `src/bufread.rs` | Buffer com `seek` que permite saltar payloads |
| `src/output.rs` | Formatação em texto e JSON |
| `src/timefmt.rs` | Parsing e formatação de tempos |

O CI (GitHub Actions) corre `nix flake check` e `nix build` em cada push.

## Licença

MIT — ver [LICENSE](LICENSE).
