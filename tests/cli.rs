//! Testes de ponta a ponta da CLI (sem precisar de media real).

use std::process::Command;

fn wwie() -> Command {
    Command::new(env!("CARGO_BIN_EXE_wwie"))
}

#[test]
fn ficheiro_inexistente_sai_1() {
    let out = wwie()
        .arg("/nao/existe/filme.mkv")
        .output()
        .expect("correr wwie");
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("ficheiro não encontrado"), "stderr: {err}");
}

#[test]
fn lote_continua_depois_de_um_erro() {
    let out = wwie()
        .args(["/nao/existe/a.mkv", "/nao/existe/b.mkv"])
        .output()
        .expect("correr wwie");
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    // Os dois erros são reportados: o primeiro não aborta o lote.
    assert_eq!(err.matches("ficheiro não encontrado").count(), 2);
}

#[test]
fn clear_cache_sem_ficheiros() {
    let tmp = std::env::temp_dir().join(format!("wwie-cache-{}", std::process::id()));
    let out = wwie()
        .env("XDG_CACHE_HOME", &tmp)
        .arg("--clear-cache")
        .output()
        .expect("correr wwie");
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("cache apagada"), "stdout: {stdout}");
}
