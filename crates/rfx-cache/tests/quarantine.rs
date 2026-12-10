//! T-391 de bout en bout : un retour arriere de correction (C-26) met l'unite en
//! quarantaine, `compatibility.db` la garde, le moteur de compatibilite (C-33) la lit, et
//! un changement d'empreinte la leve (R-551). Decision : ADR-095.

use std::fs;
use std::path::PathBuf;

use rfx_cache::quarantine::{load, FILE_NAME};
use rfx_cache::{LoadedQuarantines, Quarantines, StdFileSystem};
use rfx_decision::{verdict, CompatInputs, DetectedProperties, Source};
use rfx_model::{Fingerprint, QuarantineReason, StrategyKind, Verdict, WorkDescriptor, WorkId};
use rfx_validate::rollback::{Ledger, RollbackReason};

const WORK: WorkId = WorkId(42);

fn directory(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("rfx-quarantine-{}-{name}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    path
}

fn fingerprint(mod_set_hash: u64, bytecode_hash: u64) -> Fingerprint {
    Fingerprint {
        mod_set_hash,
        bytecode_hash,
        ..Fingerprint::default()
    }
}

fn verdict_of(quarantines: &Quarantines, current: &Fingerprint) -> (Verdict, Source) {
    let unit = WorkDescriptor::default();
    let result = verdict(&CompatInputs {
        descriptor: &unit,
        fingerprint: current,
        user: &[],
        quarantines: quarantines.of(WORK),
        detected: DetectedProperties::default(),
        learned: None,
    });
    (result.verdict, result.source)
}

#[test]
fn a_correctness_rollback_survives_the_session_and_a_new_fingerprint_lifts_it() {
    let dir = directory("session");
    let path = dir.join(FILE_NAME);
    let current = fingerprint(1, 100);
    assert!(matches!(
        load(&StdFileSystem, &path, &current).unwrap(),
        LoadedQuarantines::Missing
    ));

    let plan = Ledger::new().rollback(
        WORK,
        StrategyKind::RustBatch,
        RollbackReason::Mismatch,
        current.bytecode_hash,
    );
    let mut quarantines = Quarantines::new();
    quarantines.insert(
        WORK,
        plan.quarantine(1_793_000_000, current).expect("correction"),
    );
    quarantines.save(&StdFileSystem, &path, &current).unwrap();

    let LoadedQuarantines::Loaded(read) = load(&StdFileSystem, &path, &current).unwrap() else {
        panic!("relecture attendue");
    };
    assert_eq!(read, quarantines);
    assert_eq!(read.of(WORK)[0].reason, QuarantineReason::Mismatch);
    assert_eq!(
        verdict_of(&read, &current),
        (Verdict::ForceJava, Source::Quarantine)
    );

    // Le code de l'unite change, l'environnement non : le fichier est relu, la
    // quarantaine ne s'applique plus.
    assert_eq!(
        verdict_of(&read, &fingerprint(1, 101)),
        (Verdict::Allow, Source::Default)
    );
    // L'environnement change : le fichier est ignore, sans etre renomme.
    assert!(matches!(
        load(&StdFileSystem, &path, &fingerprint(2, 100)).unwrap(),
        LoadedQuarantines::EnvironmentChanged
    ));
    assert!(path.exists());

    fs::write(&path, b"illisible").unwrap();
    let LoadedQuarantines::SetAside { backup, .. } = load(&StdFileSystem, &path, &current).unwrap()
    else {
        panic!("mise de cote attendue");
    };
    assert!(backup.exists() && !path.exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn only_correctness_rollbacks_quarantine() {
    let current = fingerprint(1, 100);
    let quarantined = |reason| {
        Ledger::new()
            .rollback(WORK, StrategyKind::RustBatch, reason, current.bytecode_hash)
            .quarantine(5, current)
            .map(|q| (q.reason, q.verdict))
    };
    for (cause, expected) in [
        (RollbackReason::Mismatch, QuarantineReason::Mismatch),
        (RollbackReason::Fault, QuarantineReason::Panic),
        (RollbackReason::Corruption, QuarantineReason::Rollback),
        (RollbackReason::Uncompensable, QuarantineReason::Rollback),
    ] {
        assert_eq!(quarantined(cause), Some((expected, Verdict::ForceJava)));
    }
    for cause in [
        RollbackReason::Timeouts,
        RollbackReason::Conflicts,
        RollbackReason::Regression,
        RollbackReason::User,
    ] {
        assert_eq!(quarantined(cause), None, "{cause:?}");
    }
}
