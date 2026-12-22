use clap::{Parser, ValueEnum};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    name = "wwie",
    version,
    about = "A que horas termina o filme?",
    after_help = "Exemplos:\n  wwie filme.mkv\n  wwie filme.mkv --pos 12:30\n  wwie filme.mkv --start 20:15\n  wwie ep1.mkv ep2.mkv --credits ignore\n\nTempos: 12:30 = 12min30s · 1:02:30 = 1h2m30s · 45m · 90s"
)]
pub struct Cli {
    /// Um ou mais ficheiros (MKV/MP4). Vários = sessão contínua.
    #[arg(required_unless_present = "clear_cache", value_name = "FICHEIRO")]
    pub files: Vec<PathBuf>,

    /// Tempo já visto do primeiro ficheiro (12:30, 1:02:30, 45m)
    #[arg(short = 'p', long, value_name = "TEMPO")]
    pub pos: Option<String>,

    /// Hora de início (20:15). Por omissão, agora.
    #[arg(short = 's', long, value_name = "HORA")]
    pub start: Option<String>,

    /// O que fazer com os créditos
    #[arg(long, value_enum, default_value_t = CreditsArg::Both)]
    pub credits: CreditsArg,

    /// Início dos créditos à mão (1:52:00), para todos os ficheiros
    #[arg(long, value_name = "TEMPO")]
    pub credits_start: Option<String>,

    /// Mostrar segundos nas horas
    #[arg(long)]
    pub exact: bool,

    /// Saída JSON
    #[arg(long)]
    pub json: bool,

    /// Não analisar o ficheiro: só capítulos
    #[arg(long)]
    pub no_scan: bool,

    /// Ignorar a cache e voltar a analisar
    #[arg(long)]
    pub rescan: bool,

    /// Mostrar o perfil de bitrate usado na estimativa
    #[arg(long)]
    pub explain: bool,

    /// Procurar cenas depois dos créditos (ligado por omissão)
    #[arg(long)]
    pub no_post_credits: bool,

    /// Sair com código 2 se os créditos forem desconhecidos ou pouco fiáveis
    #[arg(long)]
    pub strict: bool,

    /// Apagar a cache de estimativas
    #[arg(long)]
    pub clear_cache: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
pub enum CreditsArg {
    /// Mostrar fim do filme e fim sem créditos
    Both,
    /// Contar só até ao início dos créditos
    Ignore,
    /// Mostrar só o início dos créditos
    Only,
}
