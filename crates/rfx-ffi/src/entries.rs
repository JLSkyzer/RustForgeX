//! Sous-systeme de chaque point d'entree (R-523, ADR-110). Partage par l'ABI et par
//! l'adaptateur JNI, pour qu'une panic soit imputee de la meme facon des deux cotes.

use rfx_model::Subsystem;

/// Un point d'entree : son nom publie et son sous-systeme.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Entry {
    pub(crate) name: &'static str,
    pub(crate) subsystem: Subsystem,
}

const fn entry(name: &'static str, subsystem: Subsystem) -> Entry {
    Entry { name, subsystem }
}

pub(crate) const SHUTDOWN: Entry = entry("rfx_shutdown", Subsystem::Core);
pub(crate) const NOOP: Entry = entry("rfx_noop", Subsystem::Core);
pub(crate) const HW_PROBE: Entry = entry("rfx_hw_probe", Subsystem::Core);
pub(crate) const HW_SET_FFI_COSTS: Entry = entry("rfx_hw_set_ffi_costs", Subsystem::Core);
pub(crate) const SCHED_REPORT_EXTERNAL_LOAD: Entry =
    entry("rfx_sched_report_external_load", Subsystem::LoadReport);
pub(crate) const DB_OPEN: Entry = entry("rfx_db_open", Subsystem::Database);
pub(crate) const DB_SYNC: Entry = entry("rfx_db_sync", Subsystem::Database);
pub(crate) const ANALYSIS_HIERARCHY: Entry = entry("rfx_analysis_hierarchy", Subsystem::Analysis);
pub(crate) const ANALYSIS_CLASS: Entry = entry("rfx_analysis_class", Subsystem::Analysis);
pub(crate) const ANALYSIS_STEP: Entry = entry("rfx_analysis_step", Subsystem::Analysis);
pub(crate) const ANALYSIS_REQUESTS: Entry = entry("rfx_analysis_requests", Subsystem::Analysis);
pub(crate) const TRANSFER_PROBE: Entry = entry("rfx_transfer_probe", Subsystem::Core);
pub(crate) const STATUS: Entry = entry("rfx_status", Subsystem::Core);
pub(crate) const PROFILER_REQUEST_DEPTH: Entry =
    entry("rfx_profiler_request_depth", Subsystem::Profiling);
pub(crate) const PROFILER_TOP: Entry = entry("rfx_profiler_top", Subsystem::Reports);
pub(crate) const WORKLOAD_EXPLAIN: Entry = entry("rfx_workload_explain", Subsystem::Reports);
pub(crate) const TICK_BEGIN: Entry = entry("rfx_tick_begin", Subsystem::Profiling);
pub(crate) const PHASE: Entry = entry("rfx_phase", Subsystem::Profiling);
pub(crate) const TICK_END: Entry = entry("rfx_tick_end", Subsystem::Profiling);
pub(crate) const PROBE_BUFFER_ACQUIRE: Entry =
    entry("rfx_probe_buffer_acquire", Subsystem::Profiling);
pub(crate) const PROBE_BUFFER_FLUSH: Entry = entry("rfx_probe_buffer_flush", Subsystem::Profiling);
pub(crate) const WORKLOAD_REGISTER: Entry = entry("rfx_workload_register", Subsystem::Profiling);
pub(crate) const PROBE_LEVELS: Entry = entry("rfx_probe_levels", Subsystem::Profiling);
pub(crate) const PROFILER_START: Entry = entry("rfx_profiler_start", Subsystem::Profiling);
pub(crate) const PANIC_TEST: Entry = entry("rfx_panic_test", Subsystem::Core);
pub(crate) const INIT: Entry = entry("rfx_init", Subsystem::Core);
pub(crate) const ABI_VERSION: Entry = entry("rfx_abi_version", Subsystem::Core);
