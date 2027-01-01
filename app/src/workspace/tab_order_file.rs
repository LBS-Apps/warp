//! Writes down the order of the tabs, for a program outside the app that reopens what ran in
//! them after a restart. A terminal is named by the id its programs find in
//! `WARP_TERMINAL_SESSION_UUID`, so that program knows which of them ran in which tab.
//!
//! What the last run of the app left stays beside it as `tab_order.previous.json`: by the time
//! anything can be reopened, this run has written its own.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::Mutex;

use serde::Serialize;
use warp_errors::report_error;
use warpui::{AppContext, SingletonEntity};

use super::WorkspaceRegistry;

const FILE_NAME: &str = "tab_order.json";
const PREVIOUS_FILE_NAME: &str = "tab_order.previous.json";

#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct TabPlace {
    pub(crate) terminals: Vec<String>,
    /// Whether the user dragged the tab down, out of the order the list keeps by itself.
    pub(crate) parked: bool,
}

#[derive(Serialize)]
struct TabOrder {
    tabs: Vec<TabPlace>,
}

/// What this run of the app wrote last; `None` until it has.
static WRITTEN: Mutex<Option<String>> = Mutex::new(None);

pub(super) fn record_tab_order(ctx: &AppContext) {
    let Ok(mut written) = WRITTEN.lock() else {
        return;
    };
    let dir = warp_core::paths::state_dir();
    if let Err(err) = write_tab_order(&dir, tab_order(ctx), &mut written) {
        report_error!(anyhow::Error::new(err).context("Could not write the tab order"));
    }
}

/// The tabs from top to bottom, one window after the other.
fn tab_order(ctx: &AppContext) -> Vec<TabPlace> {
    let mut window_ids = ctx.window_ids().collect::<Vec<_>>();
    window_ids.sort();
    window_ids
        .into_iter()
        .filter_map(|window_id| WorkspaceRegistry::as_ref(ctx).get(window_id, ctx))
        .flat_map(|workspace| workspace.as_ref(ctx).tab_places(ctx))
        .collect()
}

/// An empty list is not written: it is what remains while the last window closes.
fn write_tab_order(
    dir: &Path,
    tabs: Vec<TabPlace>,
    written: &mut Option<String>,
) -> io::Result<()> {
    if tabs.is_empty() {
        return Ok(());
    }
    let content = serde_json::to_string(&TabOrder { tabs })?;
    if written.as_ref() == Some(&content) {
        return Ok(());
    }
    let path = dir.join(FILE_NAME);
    if written.is_none() && path.exists() {
        fs::rename(&path, dir.join(PREVIOUS_FILE_NAME))?;
    }
    // Whoever reads it in the meantime sees the old list or the new one, never half of it.
    let unfinished = dir.join(format!("{FILE_NAME}.new"));
    fs::write(&unfinished, &content)?;
    fs::rename(&unfinished, &path)?;
    *written = Some(content);
    Ok(())
}

#[cfg(test)]
#[path = "tab_order_file_tests.rs"]
mod tests;
