pub mod claude;
pub mod codex;
pub mod copilot;
pub mod cursor;
pub mod gemini;
pub mod opencode;

use crate::model::AgentQuotaReport;
use std::thread;

pub fn collect_all() -> Vec<AgentQuotaReport> {
    let mut reports: Vec<(usize, Option<AgentQuotaReport>)> = thread::scope(|scope| {
        let h_codex = scope.spawn(|| codex::probe());
        let h_claude = scope.spawn(|| claude::probe());
        let h_opencode = scope.spawn(|| opencode::probe());
        let h_copilot = scope.spawn(|| copilot::probe());
        let h_gemini = scope.spawn(|| gemini::probe());
        let h_cursor = scope.spawn(|| cursor::probe());

        vec![
            (0, h_codex.join().ok().flatten()),
            (1, h_claude.join().ok().flatten()),
            (2, h_opencode.join().ok().flatten()),
            (3, h_copilot.join().ok().flatten()),
            (4, h_gemini.join().ok().flatten()),
            (5, h_cursor.join().ok().flatten()),
        ]
    });

    reports.sort_by_key(|(order, _)| *order);
    reports.into_iter().filter_map(|(_, r)| r).collect()
}
