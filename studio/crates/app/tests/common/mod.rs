//! Screen tests keep drawing real frames until asynchronous project work
//! has replied. Preserve all original file, UI and History assertions.
use egui_kittest::Harness;
use std::time::{Duration, Instant};
use studio_app::StudioApp;

pub fn wait_for_storage(h: &mut Harness<'_, StudioApp>) {
    let start = Instant::now();
    while h.state().storage_busy() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "Storage did not settle: {:?}",
            h.state().note
        );
        std::thread::sleep(Duration::from_millis(5));
        h.run_steps(1);
    }
    // Allow widgets to lay out after applying the reply.
    h.run_steps(2);
}
