//! T-370 : aucune fuite sur 10^6 cycles de taches.
//!
//! Composants : C-31, C-18. Cahier des charges : PARTIE 5.28.
//!
//! Le test s'installe comme allocateur global, dans son propre binaire, et tient le
//! nombre d'octets vivants du processus : alloues et pas encore rendus. Un cycle est une
//! soumission, une execution dans l'arene du worker, une fin de tache et une remise a
//! zero. Les octets vivants sont releves entre deux lots, apres une premiere tranche qui
//! laisse les files et l'arene atteindre leur taille de regime, puis apres 10^6 cycles
//! de plus. Un octet perdu par tache ferait croitre le releve d'un mega-octet.

// `GlobalAlloc` est un trait `unsafe` : l'implementer exige d'y deroger. La derogation
// s'arrete a ce fichier de test, qui ne fait que compter avant de deleguer.
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::Duration;

use rfx_scheduler::{
    JobOptions, RejectReason, Scheduler, SchedulerConfig, TaskContext, TaskGroup, TaskOutcome,
};
use rfx_taskgraph::Priority;

struct LiveBytes;

static LIVE: AtomicIsize = AtomicIsize::new(0);

/// Les tailles d'un `Layout` tiennent dans un `isize` par construction.
fn add(bytes: usize) {
    LIVE.fetch_add(bytes as isize, Ordering::Relaxed);
}

fn sub(bytes: usize) {
    LIVE.fetch_sub(bytes as isize, Ordering::Relaxed);
}

// SAFETY : toutes les operations sont deleguees telles quelles a l'allocateur systeme,
// avec le meme `Layout` et le meme pointeur. Le comptage ne touche qu'un compteur
// atomique, sans modifier la memoire rendue.
unsafe impl GlobalAlloc for LiveBytes {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = System.alloc(layout);
        if !pointer.is_null() {
            add(layout.size());
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        System.dealloc(pointer, layout);
        sub(layout.size());
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let moved = System.realloc(pointer, layout, new_size);
        if !moved.is_null() {
            add(new_size);
            sub(layout.size());
        }
        moved
    }
}

#[global_allocator]
static GLOBAL: LiveBytes = LiveBytes;

const GUARD: Duration = Duration::from_secs(120);
const BATCH: usize = 1_000;

/// Croissance toleree entre les deux releves : les reserves des files peuvent encore
/// bouger d'un bloc. C'est moins d'un dixieme d'octet par cycle mesure.
const TOLERATED: isize = 64 * 1024;

fn arena_task(cx: &mut TaskContext<'_>) -> TaskOutcome {
    match cx.arena().try_alloc_slice_fill_copy(256, 7_u32) {
        Ok(_) => TaskOutcome::Success,
        Err(_) => TaskOutcome::Rejected(RejectReason::BudgetExceeded),
    }
}

fn run_batches(scheduler: &Scheduler, batches: usize) {
    for _ in 0..batches {
        let group = TaskGroup::new();
        for _ in 0..BATCH {
            scheduler
                .submit(&group, JobOptions::new(Priority::High), arena_task)
                .unwrap();
        }
        assert!(group.wait(GUARD));
        assert_eq!(group.tally().success, BATCH as u64);
    }
}

#[test]
fn t370_a_million_task_cycles_leak_nothing() {
    let mut config = SchedulerConfig::for_machine(4);
    config.workers = 2;
    let scheduler = Scheduler::start(config).unwrap();

    run_batches(&scheduler, 100);
    let before = LIVE.load(Ordering::SeqCst);

    run_batches(&scheduler, 1_000);
    let grown = LIVE.load(Ordering::SeqCst) - before;

    assert!(
        grown <= TOLERATED,
        "T-370 : {grown} octets vivants de plus apres 10^6 cycles de taches"
    );
}
