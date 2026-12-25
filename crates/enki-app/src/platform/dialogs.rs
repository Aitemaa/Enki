//! File dialogs through the desktop's own `zenity` or `kdialog`, run off the UI thread.

use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use enki_core::APP_SHORT_NAME;
use enki_ui::jobs::{Done, Outbox};
use enki_ui::state::{Dialog, DialogKind, DialogSpec};

static OPEN: AtomicBool = AtomicBool::new(false);

/// Case-insensitive glob such as `*.[jJ][pP][gG]`.
fn glob(ext: &str) -> String {
    let body: String = ext
        .chars()
        .map(|c| {
            if c.is_ascii_alphabetic() {
                format!("[{}{}]", c.to_ascii_lowercase(), c.to_ascii_uppercase())
            } else {
                c.to_string()
            }
        })
        .collect();
    format!("*.{body}")
}

fn zenity(spec: &DialogSpec) -> Command {
    let mut c = Command::new("zenity");
    c.arg("--file-selection")
        .arg(format!("--title={} - {APP_SHORT_NAME}", spec.title));
    let mut start = spec.start.clone().into_os_string();
    match spec.kind {
        DialogKind::Save => {
            c.arg("--save");
        }
        DialogKind::Folder => {
            c.arg("--directory");
            start.push("/");
        }
        DialogKind::Open => start.push("/"),
    }
    c.arg("--filename").arg(start);
    if !spec.extensions.is_empty() {
        let globs: Vec<_> = spec.extensions.iter().map(|e| glob(e)).collect();
        c.arg(format!(
            "--file-filter={} | {}",
            spec.filter_name,
            globs.join(" ")
        ));
        c.arg("--file-filter=All files | *");
    }
    c
}

fn kdialog(spec: &DialogSpec) -> Command {
    let mut c = Command::new("kdialog");
    c.arg("--title")
        .arg(format!("{} - {APP_SHORT_NAME}", spec.title));
    c.arg(match spec.kind {
        DialogKind::Open => "--getopenfilename",
        DialogKind::Save => "--getsavefilename",
        DialogKind::Folder => "--getexistingdirectory",
    });
    c.arg(&spec.start);
    if !spec.extensions.is_empty() {
        let globs: Vec<_> = spec.extensions.iter().map(|e| format!("*.{e}")).collect();
        c.arg(format!("{} ({})", spec.filter_name, globs.join(" ")));
    }
    c
}

/// Runs the first installed dialog program. `Err` means none could be started.
fn ask(spec: &DialogSpec) -> Result<Option<PathBuf>, String> {
    use std::os::unix::ffi::OsStringExt;
    for mut command in [zenity(spec), kdialog(spec)] {
        match command.output() {
            Ok(out) if out.status.success() => {
                let mut bytes = out.stdout;
                while bytes.last().is_some_and(|b| matches!(b, b'\n' | b'\r')) {
                    bytes.pop();
                }
                let path = PathBuf::from(std::ffi::OsString::from_vec(bytes));
                return Ok((!path.as_os_str().is_empty()).then_some(path));
            }
            Ok(out) if out.status.code() == Some(1) => return Ok(None),
            Ok(_) => continue,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("The file dialog could not start: {e}")),
        }
    }
    Err(
        "Install zenity or kdialog to choose files. Dropping photos on the window also works."
            .to_string(),
    )
}

pub fn show(dialog: Dialog, spec: DialogSpec, out: Outbox) {
    if OPEN.swap(true, Ordering::AcqRel) {
        return;
    }
    let fallback = out.clone();
    let run = move || {
        let answer = ask(&spec);
        OPEN.store(false, Ordering::Release);
        out.send(match answer {
            Ok(path) => Done::Dialog(dialog, path),
            Err(e) => Done::Notice(e),
        });
    };
    if thread::Builder::new().spawn(run).is_err() {
        OPEN.store(false, Ordering::Release);
        fallback.send(Done::Notice("The file dialog could not start.".to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_match_any_letter_case() {
        assert_eq!(glob("cr3"), "*.[cC][rR]3");
    }
}
