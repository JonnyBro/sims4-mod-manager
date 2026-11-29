//! The game's own files next to Mods: Options.ini switches, caches and exception reports.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use rust_i18n::t;

/// Files and folders the game rebuilds on its own; stale ones keep old thumbnails and CAS parts.
const CACHES: [&str; 6] = [
	"localthumbcache.package",
	"localsimtexturecache.package",
	"avatarcache.package",
	"cache",
	"cachestr",
	"onlinethumbnailcache",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Options {
	/// `None` when Options.ini has no such line yet.
	pub mods_enabled: Option<bool>,
	pub scripts_enabled: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheEntry {
	pub name: String,
	pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
	/// lastException.txt or lastUIException.txt.
	pub file: String,
	pub created: String,
	/// From the build signature, like `1.126.73.1030`.
	pub game_version: Option<String>,
	pub category: String,
	pub text: String,
	/// Top-level Python packages in the traceback that are not the game's.
	pub modules: Vec<String>,
	/// The interface (Flash) failed, not a script.
	pub ui: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GameState {
	pub options: Options,
	pub running: bool,
	pub caches: Vec<CacheEntry>,
	pub reports: Vec<Report>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
	Read,
	/// Turns custom content and script mods on together, or custom content off.
	SetMods(bool),
	ClearCache,
}

/// Runs `action` and reads the state again; an error is reported next to the fresh state.
pub fn run(user_dir: &Path, action: Action) -> (GameState, Option<String>) {
	let error = match action {
		Action::Read => None,
		Action::SetMods(enabled) => set_mods(user_dir, enabled).err(),
		Action::ClearCache => {
			let errors = clear_cache(user_dir);
			(!errors.is_empty()).then(|| errors.join("\n"))
		}
	};
	(read(user_dir), error)
}

pub fn read(user_dir: &Path) -> GameState {
	GameState {
		options: read_options(user_dir),
		running: game_running(),
		caches: caches(user_dir),
		reports: read_reports(user_dir),
	}
}

fn read_options(user_dir: &Path) -> Options {
	let Ok(text) = std::fs::read_to_string(user_dir.join("Options.ini")) else {
		return Options::default();
	};
	let value = |key: &str| {
		text.lines().find_map(|line| {
			let (name, value) = line.split_once('=')?;
			name.trim()
				.eq_ignore_ascii_case(key)
				.then(|| value.trim() == "1")
		})
	};
	Options {
		mods_enabled: value("modsdisabled").map(|disabled| !disabled),
		scripts_enabled: value("scriptmodsenabled"),
	}
}

/// Edits only the two lines and keeps the file's line endings.
fn set_mods(user_dir: &Path, enabled: bool) -> Result<(), String> {
	let path = user_dir.join("Options.ini");
	let text = std::fs::read_to_string(&path)
		.map_err(|e| t!("err.io", path = path.display(), source = e).into_owned())?;
	let mut values = vec![("modsdisabled", if enabled { "0" } else { "1" })];
	if enabled {
		values.push(("scriptmodsenabled", "1"));
	}
	let updated = set_values(&text, &values);
	std::fs::write(&path, updated)
		.map_err(|e| t!("err.io", path = path.display(), source = e).into_owned())
}

fn set_values(text: &str, values: &[(&str, &str)]) -> String {
	let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
	let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
	for (key, value) in values {
		let line = format!("{key} = {value}");
		let existing = lines.iter_mut().find(|l| {
			l.split_once('=')
				.is_some_and(|(name, _)| name.trim().eq_ignore_ascii_case(key))
		});
		match existing {
			Some(existing) => *existing = line,
			None => {
				let at = lines
					.iter()
					.position(|l| l.trim().eq_ignore_ascii_case("[options]"))
					.map_or(lines.len(), |ix| ix + 1);
				lines.insert(at, line);
			}
		}
	}
	let mut out = lines.join(newline);
	out.push_str(newline);
	out
}

/// Wine shows the game's process name in /proc like a native one.
pub fn game_running() -> bool {
	let Ok(read) = std::fs::read_dir("/proc") else {
		return false;
	};
	read.flatten().any(|entry| {
		std::fs::read_to_string(entry.path().join("comm"))
			.is_ok_and(|comm| comm.trim().eq_ignore_ascii_case("TS4_x64.exe"))
	})
}

fn caches(user_dir: &Path) -> Vec<CacheEntry> {
	CACHES
		.iter()
		.filter_map(|name| {
			let path = user_dir.join(name);
			path.exists().then(|| CacheEntry {
				name: (*name).to_owned(),
				size: size_of(&path),
			})
		})
		.collect()
}

fn size_of(path: &Path) -> u64 {
	match std::fs::symlink_metadata(path) {
		Ok(meta) if meta.is_dir() => std::fs::read_dir(path)
			.map(|read| read.flatten().map(|e| size_of(&e.path())).sum())
			.unwrap_or(0),
		Ok(meta) => meta.len(),
		Err(_) => 0,
	}
}

/// Deletes for good: the game writes the caches again at start.
fn clear_cache(user_dir: &Path) -> Vec<String> {
	let mut errors = Vec::new();
	for name in CACHES {
		let path = user_dir.join(name);
		let removed = match std::fs::symlink_metadata(&path) {
			Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&path),
			Ok(_) => std::fs::remove_file(&path),
			Err(_) => continue,
		};
		if let Err(e) = removed {
			errors.push(t!("err.io", path = path.display(), source = e).into_owned());
		}
	}
	errors
}

fn read_reports(user_dir: &Path) -> Vec<Report> {
	let Ok(read) = std::fs::read_dir(user_dir) else {
		return Vec::new();
	};
	let mut reports = Vec::new();
	for entry in read.flatten() {
		let name = entry.file_name().to_string_lossy().into_owned();
		let lower = name.to_lowercase();
		let ui = lower.starts_with("lastuiexception");
		if !(ui || lower.starts_with("lastexception")) || !lower.ends_with(".txt") {
			continue;
		}
		if let Ok(text) = std::fs::read_to_string(entry.path()) {
			reports.extend(parse_reports(&text, &name, ui));
		}
	}
	reports.sort_by(|a, b| b.created.cmp(&a.created));
	reports
}

fn parse_reports(text: &str, file: &str, ui: bool) -> Vec<Report> {
	let mut reports = Vec::new();
	let mut rest = text;
	while let Some(start) = rest.find("<report>") {
		let after = &rest[start..];
		let end = after.find("</report>").map_or(after.len(), |e| e + 9);
		let report = &after[..end];
		rest = &after[end..];
		let field = |tag: &str| tag_text(report, tag).map(unescape).unwrap_or_default();
		let text = field("desyncdata");
		reports.push(Report {
			file: file.to_owned(),
			created: field("createtime"),
			game_version: version_in(&field("buildsignature")),
			category: field("categoryid"),
			modules: if ui { Vec::new() } else { modules_in(&text) },
			text,
			ui,
		});
	}
	reports
}

fn tag_text<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
	let open = format!("<{tag}>");
	let start = text.find(&open)? + open.len();
	let end = text[start..].find(&format!("</{tag}>"))? + start;
	Some(&text[start..end])
}

fn unescape(text: &str) -> String {
	let mut out = String::with_capacity(text.len());
	let mut rest = text;
	while let Some(at) = rest.find('&') {
		out.push_str(&rest[..at]);
		let tail = &rest[at..];
		let Some(end) = tail.find(';').filter(|&e| e <= 10) else {
			out.push('&');
			rest = &tail[1..];
			continue;
		};
		let entity = &tail[1..end];
		let decoded = match entity {
			"lt" => Some('<'),
			"gt" => Some('>'),
			"amp" => Some('&'),
			"quot" => Some('"'),
			"apos" => Some('\''),
			_ => entity
				.strip_prefix('#')
				.and_then(|n| n.parse::<u32>().ok())
				.and_then(char::from_u32),
		};
		match decoded {
			Some('\r') => {}
			Some(c) => out.push(c),
			None => out.push_str(&tail[..=end]),
		}
		rest = &tail[end + 1..];
	}
	out.push_str(rest);
	out
}

/// `Local.Unknown.Unknown.1.126.73.1030-1.200...` holds the game version after three words.
fn version_in(signature: &str) -> Option<String> {
	let head = signature.split('-').next()?;
	let parts: Vec<&str> = head.split('.').collect();
	let version = parts.get(3..)?.join(".");
	(!version.is_empty() && version.chars().all(|c| c.is_ascii_digit() || c == '.'))
		.then_some(version)
}

/// Game scripts live under `T:\` and `S:\`; anything else in a traceback is a mod.
fn modules_in(text: &str) -> Vec<String> {
	let mut found = BTreeSet::new();
	let mut add = |path: &str| {
		let path = path.trim();
		if path.is_empty()
			|| path.starts_with('<')
			|| path.get(1..3) == Some(":\\")
			|| path.get(1..3) == Some(":/")
		{
			return;
		}
		if let Some(root) = path.split(['\\', '/', '.']).next()
			&& !root.is_empty()
			&& root.chars().all(|c| c.is_alphanumeric() || c == '_')
		{
			found.insert(root.to_owned());
		}
	};
	for line in text.lines() {
		let line = line.trim();
		if let Some(rest) = line.strip_prefix("File \"")
			&& let Some(end) = rest.find('"')
		{
			add(&rest[..end]);
		}
		if let Some(rest) = line.strip_prefix("Failure: '")
			&& let Some(end) = rest.find('\'')
		{
			add(&rest[..end]);
		}
	}
	found.into_iter().collect()
}

/// Script files whose modules show up in `report`.
pub fn suspects<'a>(report: &Report, list: &'a crate::mods::ModList) -> Vec<&'a PathBuf> {
	list.mods
		.iter()
		.flat_map(|m| &m.files)
		.filter(|f| match &f.kind {
			Some(crate::mods::FileKind::Script { roots, .. }) => {
				roots.iter().any(|r| report.modules.contains(r))
			}
			_ => false,
		})
		.map(|f| &f.path)
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	const REPORT: &str = r#"<?xml version="1.0" ?><root>
<report><version>2</version><type>desync</type><createtime>2026-08-05 23:38:12</createtime><buildsignature>Local.Unknown.Unknown.1.126.73.1030-1.200.000.714.Release</buildsignature><categoryid>common_sim_genealogy_utils.py:10</categoryid><desyncdata>  Failure: 'sims4communitylib/utils/sims/common_sim_genealogy_utils' (x) &#13;&#10;Traceback (most recent call last):&#13;&#10;  File "T:\InGame\Gameplay\Scripts\Core\sims4\importer\utils.py", line 120, in x&#13;&#10;  File "&lt;frozen importlib._bootstrap&gt;", line 983, in y&#13;&#10;  File "sims4communitylib\utils\sims\common_sim_genealogy_utils.py", line 10, in &lt;module&gt;&#13;&#10;</desyncdata></report>
</root>"#;

	#[test]
	fn parses_a_report() {
		let reports = parse_reports(REPORT, "lastException.txt", false);
		assert_eq!(reports.len(), 1);
		let report = &reports[0];
		assert_eq!(report.created, "2026-08-05 23:38:12");
		assert_eq!(report.game_version.as_deref(), Some("1.126.73.1030"));
		assert_eq!(report.category, "common_sim_genealogy_utils.py:10");
		assert_eq!(report.modules, ["sims4communitylib"]);
		assert!(report.text.contains("<frozen importlib._bootstrap>"));
		assert!(!report.text.contains('\r'));
	}

	#[test]
	fn edits_options_ini_in_place() {
		let text = "[options]\r\nmodsdisabled = 1\r\nfoo = 2\r\n";
		let out = set_values(text, &[("modsdisabled", "0"), ("scriptmodsenabled", "1")]);
		assert_eq!(
			out,
			"[options]\r\nscriptmodsenabled = 1\r\nmodsdisabled = 0\r\nfoo = 2\r\n"
		);

		let temp = tempfile::tempdir().unwrap();
		std::fs::write(temp.path().join("Options.ini"), text).unwrap();
		assert_eq!(
			read_options(temp.path()),
			Options {
				mods_enabled: Some(false),
				scripts_enabled: None,
			}
		);
		set_mods(temp.path(), true).unwrap();
		assert_eq!(
			read_options(temp.path()),
			Options {
				mods_enabled: Some(true),
				scripts_enabled: Some(true),
			}
		);
	}

	#[test]
	fn clears_caches() {
		let temp = tempfile::tempdir().unwrap();
		std::fs::write(temp.path().join("localthumbcache.package"), b"12345").unwrap();
		std::fs::create_dir_all(temp.path().join("cachestr")).unwrap();
		std::fs::write(temp.path().join("cachestr/a.package"), b"12").unwrap();
		std::fs::write(temp.path().join("Options.ini"), b"keep").unwrap();
		let found = caches(temp.path());
		assert_eq!(found.iter().map(|c| c.size).sum::<u64>(), 7);
		assert!(clear_cache(temp.path()).is_empty());
		assert!(caches(temp.path()).is_empty());
		assert!(temp.path().join("Options.ini").exists());
	}
}
