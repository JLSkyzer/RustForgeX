//! C-27 : comptage des panics par sous-systeme et desactivation au seuil (R-523,
//! ADR-110). Maturite : `STABLE`.

use rfx_model::{Subsystem, SubsystemStatus};

/// Longueur maximale, en caracteres, du message de panic conserve.
const MAX_MESSAGE_CHARS: usize = 200;

/// Pannes d'un sous-systeme.
#[derive(Debug, Default, Clone)]
struct Fault {
    panics: u64,
    disabled: bool,
    last_entry: &'static str,
    last_message: String,
}

/// Registre des pannes, un casier par sous-systeme.
#[derive(Debug)]
pub struct FaultLedger {
    threshold: u64,
    faults: [Fault; Subsystem::ALL.len()],
}

impl FaultLedger {
    /// Registre vide ; `threshold` est `runtime.panic_threshold`, au moins 1.
    #[must_use]
    pub fn new(threshold: u32) -> Self {
        Self {
            threshold: u64::from(threshold.max(1)),
            faults: Default::default(),
        }
    }

    /// Compte une panic. Rend `true` si elle vient de desactiver le sous-systeme.
    pub fn record(&mut self, subsystem: Subsystem, entry: &'static str, message: &str) -> bool {
        let fault = &mut self.faults[subsystem as usize];
        fault.panics = fault.panics.saturating_add(1);
        fault.last_entry = entry;
        fault.last_message = message.chars().take(MAX_MESSAGE_CHARS).collect();
        let reached =
            subsystem.can_be_disabled() && !fault.disabled && fault.panics >= self.threshold;
        fault.disabled |= reached;
        reached
    }

    /// `true` si le sous-systeme est desactive.
    #[must_use]
    pub fn is_disabled(&self, subsystem: Subsystem) -> bool {
        self.faults[subsystem as usize].disabled
    }

    /// Un bit par sous-systeme desactive, au rang de [`Subsystem`].
    #[must_use]
    pub fn mask(&self) -> u8 {
        Subsystem::ALL
            .iter()
            .filter(|s| self.is_disabled(**s))
            .fold(0, |mask, s| mask | 1 << *s as u8)
    }

    /// Etat publie : les sous-systemes qui ont connu au moins une panic.
    #[must_use]
    pub fn statuses(&self) -> Vec<SubsystemStatus> {
        Subsystem::ALL
            .iter()
            .filter_map(|s| {
                let fault = &self.faults[*s as usize];
                (fault.panics > 0).then(|| SubsystemStatus {
                    name: s.name().to_owned(),
                    panics: fault.panics,
                    disabled: fault.disabled,
                    last_entry: fault.last_entry.to_owned(),
                    last_message: fault.last_message.clone(),
                })
            })
            .collect()
    }
}
