pub mod antigravity;
pub mod claude;
pub mod codex;
pub mod copilot;
pub mod gemini;
pub mod kilo;
pub mod local_ides;
pub mod omp;
pub mod opencode;

use crate::model::AgentQuotaReport;
use std::thread;

pub fn collect_all() -> Vec<AgentQuotaReport> {
    let mut reports: Vec<(usize, Option<AgentQuotaReport>)> = thread::scope(|scope| {
        let h_codex = scope.spawn(codex::probe);
        let h_claude = scope.spawn(claude::probe);
        let h_antigravity = scope.spawn(antigravity::probe);
        let h_opencode = scope.spawn(opencode::probe);
        let h_kilo = scope.spawn(kilo::probe);
        let h_copilot = scope.spawn(copilot::probe);
        let h_omp = scope.spawn(omp::probe);
        let h_cursor = scope.spawn(local_ides::probe_cursor);
        let h_trae = scope.spawn(local_ides::probe_trae);
        let h_gemini = scope.spawn(gemini::probe);
        let h_windsurf = scope.spawn(local_ides::probe_windsurf);
        let h_kiro = scope.spawn(local_ides::probe_kiro);

        vec![
            (0, h_codex.join().ok().flatten()),
            (1, h_claude.join().ok().flatten()),
            (2, h_antigravity.join().ok().flatten()),
            (3, h_opencode.join().ok().flatten()),
            (4, h_kilo.join().ok().flatten()),
            (5, h_copilot.join().ok().flatten()),
            (6, h_omp.join().ok().flatten()),
            (7, h_cursor.join().ok().flatten()),
            (8, h_trae.join().ok().flatten()),
            (9, h_gemini.join().ok().flatten()),
            (10, h_windsurf.join().ok().flatten()),
            (11, h_kiro.join().ok().flatten()),
        ]
    });

    reports.sort_by_key(|(order, _)| *order);
    reports.into_iter().filter_map(|(_, r)| r).collect()
}
