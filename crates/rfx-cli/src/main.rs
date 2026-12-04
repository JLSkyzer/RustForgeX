//! C-38 : `rfx-cli`, les commandes hors ligne.
//!
//! Cahier des charges : PARTIE 5.36. Decision : ADR-094. Maturite : `STABLE`.
//!
//! L'outil ne lit que les fichiers qu'on lui nomme et n'en modifie aucun : une base
//! illisible est signalee, jamais mise de cote comme au demarrage du jeu.
//!
//! Codes de sortie : `0` succes, `1` fichier illisible ou unite introuvable, `2` usage.

mod args;
mod bench_report;
mod database;
mod explain;
mod inspect;

use std::process::ExitCode;

const USAGE: &str = "usage :
  rfx-cli inspect <workload.db> [--owner <id>] [--heat cold|warm|hot|critical] [--top <n>]
  rfx-cli explain <workload.db> <id hexadecimal> [--mode <mode>] [--cores <n>]
  rfx-cli bench-report <reference.json> <candidat.json>";

/// Pourquoi une commande n'a rien rendu.
#[derive(Debug)]
pub enum CliError {
    /// Ligne de commande invalide.
    Usage(String),
    /// Fichier illisible, format inattendu ou unite introuvable.
    Failed(String),
}

fn run(arguments: &[String]) -> Result<String, CliError> {
    let Some((command, rest)) = arguments.split_first() else {
        return Err(CliError::Usage("aucune commande".to_owned()));
    };
    match command.as_str() {
        "inspect" => inspect::run(rest),
        "explain" => explain::run(rest),
        "bench-report" => bench_report::run(rest),
        other => Err(CliError::Usage(format!("commande inconnue : {other}"))),
    }
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match run(&arguments) {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(CliError::Usage(message)) => {
            eprintln!("{message}\n{USAGE}");
            ExitCode::from(2)
        }
        Err(CliError::Failed(message)) => {
            eprintln!("{message}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_or_missing_command_is_a_usage_error() {
        assert!(matches!(run(&[]), Err(CliError::Usage(_))));
        assert!(matches!(
            run(&["verify-jar".to_owned()]),
            Err(CliError::Usage(_))
        ));
    }
}
