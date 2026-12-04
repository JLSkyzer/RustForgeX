//! C-38 : ouvrir un `workload.db` en lecture seule. Maturite : `STABLE`.

use rfx_cache::{file, WorkloadDb};
use rfx_model::Fingerprint;

use crate::CliError;

/// Une base lue hors ligne.
#[derive(Debug)]
pub struct Opened {
    /// Empreinte d'environnement de l'en-tete.
    pub fingerprint: Fingerprint,
    /// Les unites.
    pub db: WorkloadDb,
}

/// Lit le fichier sans rien ecrire ni renommer.
///
/// # Errors
///
/// [`CliError::Failed`] si le fichier est absent ou illisible.
pub fn open(path: &str) -> Result<Opened, CliError> {
    let bytes =
        std::fs::read(path).map_err(|e| CliError::Failed(format!("{path} : illisible ({e})")))?;
    let decoded = file::decode(&bytes)
        .map_err(|e| CliError::Failed(format!("{path} : base illisible ({e:?})")))?;
    Ok(Opened {
        fingerprint: decoded.fingerprint,
        db: WorkloadDb::from_records(decoded.records),
    })
}

#[cfg(test)]
pub mod tests {
    use std::path::PathBuf;

    use rfx_cache::{file, WorkloadRecord};
    use rfx_model::{Fingerprint, Side, WorkDescriptor};

    use super::*;

    /// Une unite mesuree : `calls` appels par tick, chacun de `cpu_ns`.
    pub fn record(owner: &str, method: &str, calls: u32, cpu_ns: u64) -> WorkloadRecord {
        let mut record = WorkloadRecord::new(
            WorkDescriptor {
                owner_id: owner.to_owned(),
                class_internal_name: format!("{owner}/Unit"),
                method_name: method.to_owned(),
                method_descriptor: "()V".to_owned(),
                call_context_hash: 0,
                side: Side::Server,
            },
            Fingerprint::default(),
        );
        record.dynamics.calls_per_tick.update(f64::from(calls));
        record.dynamics.cpu_ns.record(cpu_ns);
        record.dynamics.total_calls = u64::from(calls);
        record.dynamics.refresh();
        record
    }

    /// Ecrit une base dans un fichier temporaire propre au test.
    pub fn write(name: &str, records: &[WorkloadRecord]) -> PathBuf {
        let bytes = file::encode(&Fingerprint::default(), records).unwrap();
        let path = std::env::temp_dir().join(format!("rfx-cli-{}-{name}.db", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn an_unreadable_database_is_reported_and_left_in_place() {
        let path = std::env::temp_dir().join(format!("rfx-cli-{}-bad.db", std::process::id()));
        std::fs::write(&path, b"pas une base").unwrap();
        let text = path.to_str().unwrap();
        assert!(matches!(open(text), Err(CliError::Failed(m)) if m.contains("BadMagic")));
        assert_eq!(std::fs::read(&path).unwrap(), b"pas une base");
        std::fs::remove_file(path).unwrap();
        assert!(open("absent/workload.db").is_err());
    }
}
