# wwie

[![CI](https://github.com/vde-maga/wwie/actions/workflows/ci.yml/badge.svg)](https://github.com/vde-maga/wwie/actions/workflows/ci.yml)

**A que horas termina o filme?**

`wwie` lê um MKV ou MP4 diretamente — sem `ffmpeg`, sem `ffprobe`, sem
descodificar vídeo — e diz a que horas a sessão acaba. Melhor ainda: deteta onde
começam os créditos, para saberes se vale a pena ficar até ao fim.

```
$ wwie Interstellar.mkv --start 21:00
Interstellar.mkv
  duração   2h 49m 02s
  início    21:00
  fim       23:49
  créditos  23:41  (capítulo, 8m 04s)
  fim útil  23:41
```

## Porquê mais um?

Porque `mediainfo` diz a duração mas não a hora, o `ffprobe` obriga a instalar
meio mundo, e nenhum dos dois responde à pergunta que interessa: *«a que horas
posso ir dormir?»*.

O `wwie` é um único binário Rust, sem dependências externas em runtime, que:

- lê os metadados do container em milissegundos (com `SeekHead`/`moov`, sem
  varrer o ficheiro todo);
- usa capítulos quando existem, e uma heurística de bitrate quando não existem;
- sabe lidar com sessões contínuas (vários episódios seguidos) e com a passagem
  da meia-noite;
- imprime em pt-PT, com horas a 24h, e distingue sempre **capítulo** de
  **estimado**.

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

Tempos aceites: `12:30` (mm:ss), `1:02:30` (h:mm:ss), `45m`, `90s`, `45`.
Horas: `20:15` ou `20h15`.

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
  duração   1h 36m 01s
  início    21:00
  fim       21:03
  (já estás nos créditos — faltam 3m 01s)
```

## Como é que ele sabe onde estão os créditos?

Por ordem de confiança:

1. **Capítulos nomeados** — `Credits`, `End Credits`, `Créditos`, `Générique`,
   `Abspann`, `Titoli di coda`, `Fim`… Procurados apenas na segunda metade do
   ficheiro, para não apanhar os créditos iniciais. É exato e instantâneo.
2. **Capítulo genérico + bitrate** — se a fronteira do último capítulo cai
   exatamente onde o vídeo «desliga» (caso típico de capítulos chamados só
   `Chapter 08`), usa-se essa fronteira. Fonte: `capítulo + bitrate`.
3. **Perfil de bitrate** (estimado) — nos últimos ~20 % do ficheiro mede-se o
   tamanho de cada frame de vídeo. Os créditos começam com uma queda abrupta
   (imagens quase pretas) e ficam num nível baixo até ao fim; texto a rolar
   comprime muito melhor do que imagem real. Procura-se um **degrau** — uma
   entrada muito escura seguida de um patamar baixo que se aguenta até ao fim —
   e não um valor absoluto. É isso que permite acertar em créditos com gráficos
   claros e tolerar um logotipo de canal pelo meio.

O resultado fica em cache (`~/.cache/wwie/credits.json`, indexado por caminho,
tamanho e mtime), por isso só a primeira análise é que lê o ficheiro.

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
  problema. `--explain` mostra exatamente o que foi medido.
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
