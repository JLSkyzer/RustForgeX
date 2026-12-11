//! ADR-114 : les initialiseurs statiques ne sont explores que s'ils peuvent encore
//! changer une conclusion ; non explores, l'unite est inconnue. Classes `audit/Skips`
//! de `rfx-bytecode/tests/fixtures`.

use std::path::PathBuf;

use rfx_analyzer::dataflow::{analyze_graph, workload_effects_from, DataflowLimits, DomainTable};
use rfx_analyzer::hierarchy::Skeleton;
use rfx_analyzer::thread::{thread_facts, ThreadSafetyTable};
use rfx_analyzer::{CallGraph, ClassIndex, EdgeKind, Limits, MethodRef, Unresolved};
use rfx_bytecode::ClassFile;
use rfx_model::{Domain, Precision};

const ROOTS: [(&str, &str); 4] = [
    ("clean", "()I"),
    ("unknownBeforeInitializer", "(Laudit/Skips$Hook;)I"),
    ("unknownInsideInitializer", "()I"),
    ("unknownInLambdaOnly", "(Laudit/Skips$Hook;)I"),
];

fn classes() -> Vec<ClassFile> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../rfx-bytecode/tests/fixtures/classes/audit");
    std::fs::read_dir(dir)
        .expect("classes de test")
        .map(|entry| entry.expect("entree").path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("Skips"))
        })
        .map(|path| ClassFile::parse(&std::fs::read(path).expect("lecture")).expect("lisible"))
        .collect()
}

fn index() -> ClassIndex {
    ClassIndex::from_classes(classes())
}

fn root(name: &str) -> MethodRef {
    let (name, descriptor) = ROOTS.iter().find(|(n, _)| *n == name).expect("racine");
    MethodRef::new("audit/Skips", name, descriptor)
}

fn graph(name: &str) -> CallGraph {
    CallGraph::build(&index(), &root(name), Limits::default())
}

fn initializer(class: &str) -> MethodRef {
    MethodRef::new(&format!("audit/{class}"), "<clinit>", "()V")
}

fn effects(graph: &CallGraph) -> rfx_analyzer::dataflow::WorkloadEffects {
    let index = index();
    let analysed = analyze_graph(graph, &index, &DataflowLimits::DEFAULT);
    workload_effects_from(graph, &index, &DomainTable::new(), &analysed)
}

fn skipped_edges(graph: &CallGraph) -> usize {
    graph
        .edges()
        .iter()
        .filter(|edge| edge.kind == EdgeKind::VirtualUnresolved(Unresolved::UnexploredInitializer))
        .count()
}

/// Une unite connue garde les effets de ses initialiseurs.
#[test]
fn a_known_unit_keeps_its_initializers() {
    for name in ["clean", "unknownInLambdaOnly"] {
        let graph = graph(name);
        assert!(graph.find(&initializer("Skips$Clean")).is_some(), "{name}");
        assert!(!graph.initializers_unexplored(), "{name}");
        let found = effects(&graph);
        assert!(found.writes.domains.contains(Domain::ModStatics), "{name}");
        assert_ne!(found.writes.precision, Precision::Unknown, "{name}");
    }
}

/// Une unite deja inconnue n'explore pas ses initialiseurs, et le dit : rien n'en est
/// affirme.
#[test]
fn an_already_unknown_unit_skips_its_initializers_and_stays_unknown() {
    let graph = graph("unknownBeforeInitializer");
    assert!(graph.find(&initializer("Skips$Locking")).is_none());
    assert!(graph.initializers_unexplored());
    assert_eq!(skipped_edges(&graph), 1);
    let found = effects(&graph);
    assert!(found.writes.domains.contains(Domain::Unknown));
    assert!(found.reads.domains.contains(Domain::Unknown));
    assert!(found.side_effects.unknown && found.side_effects.throws_observable);
    assert!(found.locks, "le verrou d'un initialiseur ne disparait pas");
    assert!(graph.reflection(), "ni la reflexion qu'il pourrait faire");
}

/// Le verrou, la variable de fil et la section synchronisee qu'un initialiseur non
/// explore pourrait prendre sont tenus pour presents.
#[test]
fn skipped_initializers_are_assumed_to_synchronize() {
    let graph = graph("unknownBeforeInitializer");
    let index = index();
    let analysed = analyze_graph(&graph, &index, &DataflowLimits::DEFAULT);
    let domains = DomainTable::new();
    let found = workload_effects_from(&graph, &index, &domains, &analysed);
    let thread = thread_facts(
        &graph,
        &index,
        &analysed,
        &found,
        &domains,
        &ThreadSafetyTable::new(),
        None,
    );
    assert!(thread.uses_synchronized && thread.uses_locks && thread.uses_thread_locals);
    assert!(thread.touches_non_threadsafe_api);
}

/// L'exploration des initialiseurs s'arrete des que l'un d'eux rend l'unite inconnue.
#[test]
fn exploration_stops_at_the_first_initializer_that_makes_the_unit_unknown() {
    let graph = graph("unknownInsideInitializer");
    assert!(graph.find(&initializer("Skips$Opaque")).is_some());
    // `Locking.<clinit>` est connu, mais pas parcouru.
    assert_eq!(graph.edges_from(&initializer("Skips$Locking")).count(), 0);
    assert!(graph.initializers_unexplored());
    assert!(effects(&graph).writes.domains.contains(Domain::Unknown));
}

/// Une classe encore a fournir ne fait pas conclure : le graphe obtenu tour apres tour
/// est celui de l'index complet.
#[test]
fn a_lazy_index_reaches_the_same_conclusions() {
    for (name, _) in ROOTS {
        let mut lazy = ClassIndex::new();
        for class in classes() {
            lazy.declare(
                &class.name,
                Skeleton {
                    super_name: class.super_name.clone(),
                    access: class.access,
                },
            );
        }
        let built = (0..16)
            .find_map(|_| {
                let graph = CallGraph::build(&lazy, &root(name), Limits::default());
                let requests = lazy.take_requests();
                if requests.is_empty() {
                    return Some(graph);
                }
                for wanted in requests {
                    match classes().into_iter().find(|class| class.name == wanted) {
                        Some(class) => lazy.insert(class),
                        None => lazy.declare_absent(&wanted),
                    }
                }
                None
            })
            .expect("converge");
        let eager = graph(name);
        assert_eq!(
            built.initializers_unexplored(),
            eager.initializers_unexplored(),
            "{name}"
        );
        let (built, eager) = (effects(&built), effects(&eager));
        assert_eq!(built.writes, eager.writes, "{name}");
        assert_eq!(built.reads, eager.reads, "{name}");
        assert_eq!(built.locks, eager.locks, "{name}");
    }
}
