use std::path::Path;

const TITLE: &str = "Accord crashed";

/// The crash reporter starts without the main application or GPU renderer.
pub fn show_crash_dialog(report: Option<&Path>) {
    let details = report.map_or_else(
        || "The crash report could not be saved.".to_owned(),
        |path| format!(
            "Crash report saved to:\n{}\n\nReview the report for private data before sharing it.",
            path.display()
        ),
    );
    show(details);
}

#[cfg(any(windows, target_os = "macos"))]
fn show(details: String) {
    use rfd::{MessageButtons, MessageDialog, MessageLevel};

    MessageDialog::new()
        .set_level(MessageLevel::Error)
        .set_title(TITLE)
        .set_description(details)
        .set_buttons(MessageButtons::Ok)
        .show();
}

#[cfg(not(any(windows, target_os = "macos")))]
fn show(details: String) {
    use iced::{
        Element, Task,
        widget::{button, column, scrollable, text},
    };

    #[derive(Debug, Clone)]
    struct Close;

    struct CrashReport(String);

    fn view(report: &CrashReport) -> Element<'_, Close> {
        column![
            text(TITLE).size(24),
            scrollable(text(report.0.as_str())).height(iced::Fill),
            button("Close").on_press(Close),
        ]
        .padding(20)
        .spacing(16)
        .into()
    }

    let update = |_: &mut CrashReport, Close| iced::exit();
    crate::renderer::choose(false);
    if let Err(error) = iced::application(
        move || (CrashReport(details.clone()), Task::none()),
        update,
        view,
    )
    .title(TITLE)
    .window_size((520.0, 270.0))
    .centered()
    .run()
    {
        eprintln!("Could not show the Accord crash dialog: {error}");
    }
}
