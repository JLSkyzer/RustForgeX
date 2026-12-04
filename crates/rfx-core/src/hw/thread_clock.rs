//! C-45 : temps processeur du fil appelant.
//!
//! Une duree murale ne dit pas si le fil calculait ou attendait que le systeme lui
//! rende un coeur. Cette horloge n'avance que lorsque le fil appelant s'execute.
//!
//! Windows ne publie que des **cycles** (`QueryThreadCycleTime` ; `GetThreadTimes`
//! n'avance que par pas de plusieurs millisecondes) : leur frequence est mesuree a
//! l'ouverture. Linux publie directement des nanosecondes. Ailleurs, ou sur refus du
//! systeme, il n'y a pas d'horloge : rien n'est devine.
//!
//! # Justification du code `unsafe` (PARTIE 19.1)
//!
//! Un appel systeme par plateforme, qui n'ecrit que dans une variable locale
//! possedee par l'appelant et ne conserve aucun pointeur.

#![allow(unsafe_code)]

use std::time::Duration;

/// Horloge processeur d'un fil. Les lectures ne se comparent qu'au sein d'un fil.
#[derive(Debug, Clone, Copy)]
pub struct ThreadClock {
    /// Unites de [`Self::read`] par microseconde d'execution.
    per_us: u64,
}

impl ThreadClock {
    /// Etalonne l'horloge sur le fil appelant (quelques millisecondes sous Windows).
    #[must_use]
    pub fn calibrate() -> Option<Self> {
        sys::units_per_us().map(|per_us| Self { per_us })
    }

    /// Position de l'horloge du fil appelant, en unites propres a la plateforme.
    #[must_use]
    pub fn read(self) -> Option<u64> {
        sys::read()
    }

    /// Temps d'execution entre deux lectures du meme fil.
    #[must_use]
    pub fn between(self, from: u64, to: u64) -> Duration {
        let units = u128::from(to.saturating_sub(from));
        let nanos = units * 1_000 / u128::from(self.per_us);
        Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
    }
}

#[cfg(target_os = "windows")]
mod sys {
    use std::time::{Duration, Instant};

    /// Attentes actives d'etalonnage : leur nombre et leur duree.
    const ROUNDS: usize = 3;
    const ROUND: Duration = Duration::from_millis(2);

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThread() -> isize;
        fn QueryThreadCycleTime(thread: isize, cycles: *mut u64) -> i32;
    }

    pub(super) fn read() -> Option<u64> {
        let mut cycles = 0_u64;
        // SAFETY : `GetCurrentThread` renvoie un pseudo-identifiant toujours valide
        // pour le fil appelant ; `cycles` est locale et vit au-dela de l'appel.
        let ok = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
        (ok != 0).then_some(cycles)
    }

    /// Une attente preemptee compte moins de cycles pour la meme duree : la
    /// frequence la plus haute est la plus proche de la vraie.
    pub(super) fn units_per_us() -> Option<u64> {
        let mut best = 0_u64;
        for _ in 0..ROUNDS {
            let from = read()?;
            let started = Instant::now();
            while started.elapsed() < ROUND {
                std::hint::spin_loop();
            }
            let micros = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
            best = best.max(read()?.saturating_sub(from) / micros.max(1));
        }
        (best > 0).then_some(best)
    }
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
mod sys {
    /// `struct timespec` sur les plateformes 64 bits.
    #[repr(C)]
    struct Timespec {
        seconds: i64,
        nanos: i64,
    }

    /// `CLOCK_THREAD_CPUTIME_ID` (time.h).
    const THREAD_CPUTIME: i32 = 3;

    extern "C" {
        fn clock_gettime(clock: i32, out: *mut Timespec) -> i32;
    }

    pub(super) fn read() -> Option<u64> {
        let mut time = Timespec {
            seconds: 0,
            nanos: 0,
        };
        // SAFETY : `time` est une structure locale `#[repr(C)]` de la disposition
        // attendue sur 64 bits, et vit au-dela de l'appel.
        let status = unsafe { clock_gettime(THREAD_CPUTIME, &mut time) };
        if status != 0 {
            return None;
        }
        let seconds = u64::try_from(time.seconds).ok()?;
        let nanos = u64::try_from(time.nanos).ok()?;
        seconds.checked_mul(1_000_000_000)?.checked_add(nanos)
    }

    pub(super) fn units_per_us() -> Option<u64> {
        read().map(|_| 1_000)
    }
}

#[cfg(not(any(
    target_os = "windows",
    all(target_os = "linux", target_pointer_width = "64")
)))]
mod sys {
    pub(super) fn read() -> Option<u64> {
        None
    }

    pub(super) fn units_per_us() -> Option<u64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// Un fil qui dort n'avance presque pas ; un fil qui calcule avance. Les bornes
    /// sont larges : la machine d'essai peut etre chargee.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    #[test]
    fn the_thread_clock_advances_with_work_and_not_with_sleep() {
        let clock = ThreadClock::calibrate().expect("horloge processeur du fil");

        let from = clock.read().expect("lecture");
        std::thread::sleep(Duration::from_millis(60));
        let asleep = clock.between(from, clock.read().expect("lecture"));

        let from = clock.read().expect("lecture");
        let started = Instant::now();
        let mut spins = 0_u64;
        while clock.between(from, clock.read().expect("lecture")) < Duration::from_millis(5) {
            spins = std::hint::black_box(spins + 1);
            assert!(started.elapsed() < Duration::from_secs(20), "horloge figee");
        }

        assert!(
            asleep < Duration::from_millis(30),
            "sommeil compte : {asleep:?}"
        );
        assert!(spins > 0);
    }
}
