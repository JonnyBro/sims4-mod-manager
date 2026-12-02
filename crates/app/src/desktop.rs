//! Menu entry and icon in ~/.local/share.

use std::path::{Path, PathBuf};

const DESKTOP: &str = include_str!("../assets/desktop/sims4-mod-manager.desktop");
const ICON: &str = include_str!("../assets/desktop/sims4-mod-manager.svg");

struct Files {
	applications: PathBuf,
	desktop: PathBuf,
	icon: PathBuf,
}

fn files() -> Option<Files> {
	let data = directories::BaseDirs::new()?.data_dir().to_path_buf();
	let applications = data.join("applications");
	Some(Files {
		desktop: applications.join("sims4-mod-manager.desktop"),
		applications,
		icon: data.join("icons/hicolor/scalable/apps/sims4-mod-manager.svg"),
	})
}

/// Full path to the binary: release archives rarely land in PATH.
fn desktop_entry(exe: &Path) -> String {
	let exe = exe.display().to_string();
	let quoted = if exe.contains([' ', '"', '\\', '$', '`']) {
		format!(
			"\"{}\"",
			exe.replace('\\', "\\\\")
				.replace('"', "\\\"")
				.replace('$', "\\$")
				.replace('`', "\\`")
		)
	} else {
		exe
	};
	DESKTOP.replace("Exec=sims4-mod-manager %U", &format!("Exec={quoted} %U"))
}

pub fn is_installed() -> bool {
	files().is_some_and(|f| f.desktop.exists())
}

pub fn install() -> Result<(), String> {
	let files = files().ok_or("no home folder")?;
	let exe = s4mm_core::app_update::current_exe().map_err(|e| e.to_string())?;
	for (path, text) in [
		(&files.desktop, desktop_entry(&exe)),
		(&files.icon, ICON.to_owned()),
	] {
		if let Some(dir) = path.parent() {
			std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
		}
		std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))?;
	}
	refresh_caches(&files);
	handle_nxm();
	Ok(())
}

/// Makes "Mod Manager Download" on Nexus open this app.
fn handle_nxm() {
	let status = std::process::Command::new("xdg-mime")
		.args([
			"default",
			"sims4-mod-manager.desktop",
			"x-scheme-handler/nxm",
		])
		.stdout(std::process::Stdio::null())
		.stderr(std::process::Stdio::null())
		.status();
	if let Err(e) = status {
		tracing::warn!("xdg-mime: {e}");
	}
}

pub fn uninstall() -> Result<(), String> {
	let files = files().ok_or("no home folder")?;
	for path in [&files.desktop, &files.icon] {
		match std::fs::remove_file(path) {
			Ok(()) => {}
			Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
			Err(e) => return Err(format!("{}: {e}", path.display())),
		}
	}
	refresh_caches(&files);
	Ok(())
}

/// Keeps the installed entry current after the binary moved or updated.
pub fn refresh_if_installed() {
	let Some(files) = files() else {
		return;
	};
	let Ok(current) = std::fs::read_to_string(&files.desktop) else {
		return;
	};
	let Ok(exe) = s4mm_core::app_update::current_exe() else {
		return;
	};
	let up_to_date = current == desktop_entry(&exe)
		&& std::fs::read_to_string(&files.icon).is_ok_and(|t| t == ICON);
	if !up_to_date && let Err(e) = install() {
		tracing::warn!("could not update the menu entry: {e}");
	}
}

/// The tool is optional; desktops rescan on their own.
fn refresh_caches(files: &Files) {
	let status = std::process::Command::new("update-desktop-database")
		.arg(&files.applications)
		.stdout(std::process::Stdio::null())
		.stderr(std::process::Stdio::null())
		.status();
	if let Err(e) = status {
		tracing::debug!("update-desktop-database: {e}");
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn exec_uses_full_path() {
		let entry = desktop_entry(Path::new("/opt/s4mm/sims4-mod-manager"));
		assert!(entry.contains("\nExec=/opt/s4mm/sims4-mod-manager %U\n"));
		let entry = desktop_entry(Path::new("/home/me/My Apps/sims4-mod-manager"));
		assert!(entry.contains("\nExec=\"/home/me/My Apps/sims4-mod-manager\" %U\n"));
	}
}
