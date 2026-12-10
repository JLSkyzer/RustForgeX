//! Regressions des constats de l'audit de l'analyseur, sur les classes `audit` de
//! `rfx-bytecode/tests/fixtures`. L'index ne contient pas le JDK.

use std::path::PathBuf;

use rfx_analyzer::dataflow::{
    analyze, intraprocedural_effects, workload_effects, DataflowLimits, DomainTable,
    WorkloadEffects,
};
use rfx_analyzer::{CallGraph, ClassIndex, Limits, MethodRef};
use rfx_bytecode::ClassFile;
use rfx_model::{Domain, Domains, Precision};

fn classes() -> Vec<ClassFile> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../rfx-bytecode/tests/fixtures/classes/audit");
    std::fs::read_dir(dir)
        .expect("classes de test")
        .map(|entry| {
            let bytes = std::fs::read(entry.expect("entree").path()).expect("lecture");
            ClassFile::parse(&bytes).expect("lisible")
        })
        .collect()
}

fn index() -> ClassIndex {
    ClassIndex::from_classes(classes())
}

fn effects(class: &str, name: &str, descriptor: &str) -> WorkloadEffects {
    let index = index();
    let root = MethodRef::new(&format!("audit/{class}"), name, descriptor);
    let graph = CallGraph::build(&index, &root, Limits::default());
    workload_effects(
        &graph,
        &index,
        &DomainTable::new(),
        &DataflowLimits::DEFAULT,
    )
}

/// `true` si la publication est vue et l'ecriture qui la suit comptee comme partagee
/// (un element de tableau partage est du domaine `Unknown`).
fn published_write_is_shared(found: &WorkloadEffects) -> bool {
    found.writes.domains.contains(Domain::ModStatics)
        && found.writes.domains.contains(Domain::Unknown)
}

#[test]
fn a_reference_read_back_from_a_local_container_can_be_published() {
    let missed: Vec<&str> = [
        "throughCallee",
        "throughArray",
        "throughField",
        "calleeReadsContents",
        "calleeOfCalleeReadsContents",
        "calleeReturnsContents",
        "nested",
    ]
    .into_iter()
    .filter(|name| !published_write_is_shared(&effects("Containers", name, "()V")))
    .collect();
    assert!(missed.is_empty(), "ecriture tenue pour locale : {missed:?}");
}

#[test]
fn the_intraprocedural_phase_sees_the_read_back_too() {
    let all = classes();
    let class = all
        .iter()
        .find(|c| c.name == "audit/Containers")
        .expect("Containers");
    let method = class.method("throughArray", "()V").expect("throughArray");
    let facts = analyze(class, method, &DataflowLimits::DEFAULT).expect("analysable");
    let found = intraprocedural_effects(&facts, &index(), &DomainTable::new());
    assert!(
        found.writes.domains.contains(Domain::Unknown),
        "{:?}",
        found.writes
    );
}

#[test]
fn a_bound_method_reference_makes_its_captured_receiver_escape() {
    // La capture s'echappe dans l'objet cree : l'ecriture qui suit est partagee, et un
    // champ d'une classe sans ancre est du domaine `Unknown`.
    let missed: Vec<&str> = [
        "boundVirtual",
        "boundPrivate",
        "boundInterface",
        "boundThenDropped",
    ]
    .into_iter()
    .filter(|name| {
        !effects("Bound", name, "()V")
            .writes
            .domains
            .contains(Domain::Unknown)
    })
    .collect();
    assert!(missed.is_empty(), "capture tenue pour locale : {missed:?}");
}

#[test]
fn a_dynamic_constant_runs_an_unknown_bootstrap() {
    // `audit/Condy.runs` compte les executions des amorcages (verifie sur la JVM par le
    // generateur) : aucune de ces racines n'est sans effet.
    let missed: Vec<&str> = [
        ("ldcInt", "()I"),
        ("ldcLong", "()J"),
        ("ldcText", "()Ljava/lang/String;"),
        ("concat", "()Ljava/lang/String;"),
    ]
    .into_iter()
    .filter(|(name, descriptor)| {
        let found = effects("Condy", name, descriptor);
        !(found.side_effects.unknown
            && found.writes.domains.contains(Domain::Unknown)
            && found.writes.precision == Precision::Unknown
            && found.causes.unresolved_sites == 1)
    })
    .map(|(name, _)| name)
    .collect();
    assert!(missed.is_empty(), "amorcage invisible : {missed:?}");
}

#[test]
fn a_synchronized_method_takes_a_lock() {
    // Racine ou appelee, statique ou d'instance ; comme pour `monitorenter` sur un
    // parametre, le receveur local chez l'appelant n'efface pas le verrou.
    let missed: Vec<&str> = ["instance", "statics", "callsStatics", "callsInstance"]
        .into_iter()
        .filter(|name| !effects("Synced", name, "()V").locks)
        .collect();
    assert!(missed.is_empty(), "verrou invisible : {missed:?}");
    assert!(!effects("Synced", "plain", "()V").locks);
}

#[test]
fn the_intraprocedural_phase_sees_a_synchronized_method_lock() {
    let all = classes();
    let class = all
        .iter()
        .find(|c| c.name == "audit/Synced")
        .expect("Synced");
    let missed: Vec<&str> = ["instance", "statics"]
        .into_iter()
        .filter(|name| {
            let method = class.method(name, "()V").expect("methode");
            let facts = analyze(class, method, &DataflowLimits::DEFAULT).expect("analysable");
            !intraprocedural_effects(&facts, &index(), &DomainTable::new()).locks
        })
        .collect();
    assert!(missed.is_empty(), "verrou invisible : {missed:?}");
}

#[test]
fn an_implicit_static_initializer_is_part_of_the_unit() {
    // Chaque initialiseur ecrit un element d'un tableau partage : domaine `Unknown`.
    let missed: Vec<&str> = [
        ("readStatic", "()I"),
        ("writeStatic", "()V"),
        ("construct", "()V"),
        ("callStatic", "()V"),
        ("constructChild", "()V"),
        ("callMarker", "()V"),
        ("referenceStatic", "()Ljava/lang/Runnable;"),
        ("referenceConstructor", "()Ljava/util/function/Supplier;"),
    ]
    .into_iter()
    .filter(|(name, descriptor)| {
        !effects("Inits", name, descriptor)
            .writes
            .domains
            .contains(Domain::Unknown)
    })
    .map(|(name, _)| name)
    .collect();
    assert!(missed.is_empty(), "initialiseur absent : {missed:?}");
}

#[test]
fn contents_never_read_back_stay_local() {
    for name in ["keptInside", "calleeOnlyWrites"] {
        let found = effects("Containers", name, "()V");
        assert_eq!(found.writes.domains, Domains::EMPTY, "{name}");
        assert_eq!(found.writes.precision, Precision::Exact, "{name}");
    }
}
